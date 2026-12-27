/**
 * The base components of the ordinary windows (panel, settings). Dark only; every colour, font
 * and radius comes from the tokens in src/app.css.
 *
 * Each component takes `class` for layout (a width, a margin, a flex or grid placement). The
 * components' own styles are not in a cascade layer and Tailwind's utilities are, so a utility
 * cannot restyle what a component already sets (its colours, height, padding): use the props.
 */
export { default as Button } from './Button.svelte';
export { default as Icon } from './Icon.svelte';
export { default as IconButton } from './IconButton.svelte';
export { default as Kbd } from './Kbd.svelte';
export { default as Notice } from './Notice.svelte';
export { default as Row } from './Row.svelte';
export { default as Section } from './Section.svelte';
export { default as Segmented } from './Segmented.svelte';
export { default as Select } from './Select.svelte';
export { default as Spinner } from './Spinner.svelte';
export { default as StateBadge } from './StateBadge.svelte';
export { default as TextArea } from './TextArea.svelte';
export { default as TextField } from './TextField.svelte';
export { default as Toggle } from './Toggle.svelte';
export { chordKeys, keyCap, spokenChord } from './chord';
export { ICON_NAMES, type IconName } from './icons';
export type { SegmentedOption, SelectOption } from './types';
