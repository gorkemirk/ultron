//! The bookkeeping of the hotkey thread, without the Win32 calls: which chords are registered,
//! which are held down right now, and what has to be told to the rest of the app.
//!
//! The thread in `win32.rs` owns one [`Bindings`] and feeds it what Windows reports. The two
//! calls that change system state go through the [`System`] trait, so all of this runs in unit
//! tests against a fake.

use super::vk::{self, Registration};

/// A registered chord went down or was let go. The number is the id it was registered under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Pressed(i32),
    Released(i32),
}

/// Why Windows did not accept a registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Another program (or another registration of ours) owns the chord.
    InUse,
    Other,
}

pub type Outcome = Result<(), Refusal>;

/// The two system calls behind a registration.
pub trait System {
    fn register(&mut self, id: i32, registration: Registration) -> Outcome;
    fn unregister(&mut self, id: i32);
}

#[derive(Debug, Default)]
pub struct Bindings {
    /// What Windows currently has registered for us.
    registered: Vec<(i32, Registration)>,
    /// Ids of the chords that are down, as far as we know.
    held: Vec<i32>,
}

impl Bindings {
    /// Makes the registrations match `wanted` (at most one entry per id) and returns the outcome
    /// for every wanted id, plus the releases of chords that were held when they went away.
    ///
    /// What is already registered as wanted is left alone, so an unrelated change neither opens
    /// a gap in which the chord does nothing nor cuts off a chord that is being held. What
    /// Windows refused the last time is tried again. Everything that has to go is unregistered
    /// before anything new is registered, so two actions can swap their chords.
    pub fn apply(
        &mut self,
        wanted: &[(i32, Registration)],
        system: &mut impl System,
    ) -> (Vec<(i32, Outcome)>, Vec<Edge>) {
        let (keep, drop): (Vec<_>, Vec<_>) = self
            .registered
            .iter()
            .copied()
            .partition(|entry| wanted.contains(entry));
        for (id, _) in &drop {
            system.unregister(*id);
        }
        self.registered = keep;
        let edges = self.release_unless(|bindings, id| bindings.registration(id).is_some());

        let mut outcomes = Vec::with_capacity(wanted.len());
        for &(id, registration) in wanted {
            let outcome = if self.registered.contains(&(id, registration)) {
                Ok(())
            } else {
                let outcome = system.register(id, registration);
                if outcome.is_ok() {
                    self.registered.push((id, registration));
                }
                outcome
            };
            outcomes.push((id, outcome));
        }
        (outcomes, edges)
    }

    /// Windows reported that the chord registered under `id` was pressed.
    ///
    /// Registrations ask for no auto-repeat, so a press of a chord we believe held means its
    /// release went unnoticed: report that first. A press of something that is not registered
    /// (a message that was already on its way when the chord was unregistered) is ignored.
    pub fn pressed(&mut self, id: i32) -> Vec<Edge> {
        if self.registration(id).is_none() {
            return Vec::new();
        }
        if self.held.contains(&id) {
            vec![Edge::Released(id), Edge::Pressed(id)]
        } else {
            self.held.push(id);
            vec![Edge::Pressed(id)]
        }
    }

    /// Looks at the keyboard (`down` says whether a virtual key is down) and reports the chords
    /// that were let go since the last look.
    pub fn poll(&mut self, down: impl Fn(u32) -> bool) -> Vec<Edge> {
        self.release_unless(|bindings, id| {
            bindings
                .registration(id)
                .is_some_and(|registration| vk::is_held(registration, &down))
        })
    }

    /// Whether any chord is held, which is when the keyboard has to be watched.
    pub fn anything_held(&self) -> bool {
        !self.held.is_empty()
    }

    fn registration(&self, id: i32) -> Option<Registration> {
        self.registered
            .iter()
            .find(|(registered, _)| *registered == id)
            .map(|(_, registration)| *registration)
    }

    fn release_unless(&mut self, still_held: impl Fn(&Bindings, i32) -> bool) -> Vec<Edge> {
        let (held, released): (Vec<i32>, Vec<i32>) =
            self.held.iter().partition(|id| still_held(self, **id));
        self.held = held;
        released.into_iter().map(Edge::Released).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TALK: i32 = 1;
    const PANEL: i32 = 2;

    const CTRL_ALT_SPACE: Registration = Registration {
        modifiers: vk::MOD_CONTROL | vk::MOD_ALT,
        vk: 0x20,
    };
    const CTRL_ALT_SHIFT_SPACE: Registration = Registration {
        modifiers: vk::MOD_CONTROL | vk::MOD_ALT | vk::MOD_SHIFT,
        vk: 0x20,
    };
    const F9: Registration = Registration {
        modifiers: 0,
        vk: 0x78,
    };

    const VK_SPACE: u32 = 0x20;
    const VK_CONTROL: u32 = 0x11;
    const VK_ALT: u32 = 0x12;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Register(i32, Registration),
        Unregister(i32),
    }

    /// Stands in for Windows: remembers the calls and behaves like the real table of hotkeys,
    /// in which a chord belongs to one owner at a time.
    #[derive(Default)]
    struct FakeSystem {
        calls: Vec<Call>,
        ours: Vec<(i32, Registration)>,
        /// Chords another program owns.
        taken: Vec<Registration>,
        /// Chords Windows refuses for some other reason.
        broken: Vec<Registration>,
    }

    impl System for FakeSystem {
        fn register(&mut self, id: i32, registration: Registration) -> Outcome {
            self.calls.push(Call::Register(id, registration));
            if self.broken.contains(&registration) {
                return Err(Refusal::Other);
            }
            let ours = self.ours.iter().any(|(_, chord)| *chord == registration);
            if ours || self.taken.contains(&registration) {
                return Err(Refusal::InUse);
            }
            self.ours.push((id, registration));
            Ok(())
        }

        fn unregister(&mut self, id: i32) {
            self.calls.push(Call::Unregister(id));
            self.ours.retain(|(ours, _)| *ours != id);
        }
    }

    fn defaults() -> Vec<(i32, Registration)> {
        vec![(TALK, CTRL_ALT_SPACE), (PANEL, CTRL_ALT_SHIFT_SPACE)]
    }

    #[test]
    fn registers_what_is_wanted() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        let (outcomes, edges) = bindings.apply(&defaults(), &mut system);
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Ok(()))]);
        assert!(edges.is_empty());
        assert_eq!(system.ours, defaults());
    }

    #[test]
    fn applying_the_same_again_touches_nothing() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        system.calls.clear();
        let (outcomes, _) = bindings.apply(&defaults(), &mut system);
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Ok(()))]);
        assert!(system.calls.is_empty());
    }

    #[test]
    fn changing_one_chord_leaves_the_other_alone() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        system.calls.clear();
        let (outcomes, _) = bindings.apply(&[(TALK, CTRL_ALT_SPACE), (PANEL, F9)], &mut system);
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Ok(()))]);
        assert_eq!(
            system.calls,
            [Call::Unregister(PANEL), Call::Register(PANEL, F9)]
        );
    }

    #[test]
    fn two_actions_can_swap_their_chords() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        system.calls.clear();
        let swapped = [(TALK, CTRL_ALT_SHIFT_SPACE), (PANEL, CTRL_ALT_SPACE)];
        let (outcomes, _) = bindings.apply(&swapped, &mut system);
        // Both would be "in use" if either were registered before the other was released.
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Ok(()))]);
        assert_eq!(
            system.calls,
            [
                Call::Unregister(TALK),
                Call::Unregister(PANEL),
                Call::Register(TALK, CTRL_ALT_SHIFT_SPACE),
                Call::Register(PANEL, CTRL_ALT_SPACE),
            ]
        );
    }

    #[test]
    fn a_chord_that_is_turned_off_is_unregistered() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        let (outcomes, _) = bindings.apply(&[(TALK, CTRL_ALT_SPACE)], &mut system);
        assert_eq!(outcomes, [(TALK, Ok(()))]);
        assert_eq!(system.ours, [(TALK, CTRL_ALT_SPACE)]);
        let (outcomes, _) = bindings.apply(&[], &mut system);
        assert!(outcomes.is_empty());
        assert!(system.ours.is_empty());
    }

    #[test]
    fn a_chord_another_program_owns_is_reported_and_tried_again_later() {
        let mut system = FakeSystem {
            taken: vec![CTRL_ALT_SPACE],
            ..FakeSystem::default()
        };
        let mut bindings = Bindings::default();
        let (outcomes, _) = bindings.apply(&defaults(), &mut system);
        assert_eq!(outcomes, [(TALK, Err(Refusal::InUse)), (PANEL, Ok(()))]);

        // Still taken: asked again, refused again, and the working chord is not touched.
        system.calls.clear();
        let (outcomes, _) = bindings.apply(&defaults(), &mut system);
        assert_eq!(outcomes, [(TALK, Err(Refusal::InUse)), (PANEL, Ok(()))]);
        assert_eq!(system.calls, [Call::Register(TALK, CTRL_ALT_SPACE)]);

        // The other program let go of it.
        system.taken.clear();
        let (outcomes, _) = bindings.apply(&defaults(), &mut system);
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Ok(()))]);
    }

    #[test]
    fn other_refusals_are_told_apart() {
        let mut system = FakeSystem {
            broken: vec![F9],
            ..FakeSystem::default()
        };
        let mut bindings = Bindings::default();
        let (outcomes, _) = bindings.apply(&[(TALK, F9)], &mut system);
        assert_eq!(outcomes, [(TALK, Err(Refusal::Other))]);
    }

    #[test]
    fn the_same_chord_for_two_actions_works_for_the_first_only() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        let (outcomes, _) = bindings.apply(
            &[(TALK, CTRL_ALT_SPACE), (PANEL, CTRL_ALT_SPACE)],
            &mut system,
        );
        assert_eq!(outcomes, [(TALK, Ok(())), (PANEL, Err(Refusal::InUse))]);
    }

    #[test]
    fn a_press_is_reported_once_and_a_release_when_the_keys_go_up() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        assert!(!bindings.anything_held());

        assert_eq!(bindings.pressed(TALK), [Edge::Pressed(TALK)]);
        assert!(bindings.anything_held());

        let all_down = |vk: u32| [VK_SPACE, VK_CONTROL, VK_ALT].contains(&vk);
        assert!(bindings.poll(all_down).is_empty());
        assert!(bindings.anything_held());

        // Letting go of a modifier is letting go of the chord.
        let space_only = |vk: u32| vk == VK_SPACE;
        assert_eq!(bindings.poll(space_only), [Edge::Released(TALK)]);
        assert!(!bindings.anything_held());
        assert!(bindings.poll(|_| false).is_empty());
    }

    #[test]
    fn a_press_while_held_reports_the_release_that_was_missed() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        bindings.pressed(TALK);
        assert_eq!(
            bindings.pressed(TALK),
            [Edge::Released(TALK), Edge::Pressed(TALK)]
        );
        assert_eq!(bindings.poll(|_| false), [Edge::Released(TALK)]);
    }

    #[test]
    fn two_chords_are_tracked_separately() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&[(TALK, CTRL_ALT_SPACE), (PANEL, F9)], &mut system);
        bindings.pressed(TALK);
        bindings.pressed(PANEL);
        // F9 goes up, the talk chord stays down.
        let down = |vk: u32| [VK_SPACE, VK_CONTROL, VK_ALT].contains(&vk);
        assert_eq!(bindings.poll(down), [Edge::Released(PANEL)]);
        assert!(bindings.anything_held());
    }

    #[test]
    fn a_press_of_something_unregistered_is_ignored() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        assert!(bindings.pressed(TALK).is_empty());
        bindings.apply(&[(TALK, CTRL_ALT_SPACE)], &mut system);
        assert!(bindings.pressed(PANEL).is_empty());
        assert!(bindings.pressed(77).is_empty());
        assert!(!bindings.anything_held());
    }

    #[test]
    fn unregistering_a_held_chord_releases_it() {
        let mut system = FakeSystem::default();
        let mut bindings = Bindings::default();
        bindings.apply(&defaults(), &mut system);
        bindings.pressed(TALK);

        // An unrelated change does not interrupt the hold.
        let (_, edges) = bindings.apply(&[(TALK, CTRL_ALT_SPACE), (PANEL, F9)], &mut system);
        assert!(edges.is_empty());
        assert!(bindings.anything_held());

        // Rebinding the held chord does, and so does suspending everything.
        let (_, edges) = bindings.apply(&[(TALK, F9)], &mut system);
        assert_eq!(edges, [Edge::Released(TALK)]);
        assert!(!bindings.anything_held());

        bindings.pressed(TALK);
        let (_, edges) = bindings.apply(&[], &mut system);
        assert_eq!(edges, [Edge::Released(TALK)]);
        // A late message about the old registration changes nothing.
        assert!(bindings.pressed(TALK).is_empty());
    }
}
