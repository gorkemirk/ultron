<script lang="ts">
  import { onMount } from 'svelte';
  import { formatVoiceError, isMicrophoneError, LiveAudioController } from '../../lib/audio/webrtc';
  import { orbStateName } from '../../lib/i18n';
  import { on } from '../../lib/ipc/core';
  import { log } from '../../lib/ipc/log';
  import {
    currentOrbState,
    onOrbHover,
    onOrbLevels,
    onOrbState,
    type OrbState,
  } from '../../lib/ipc/orb';
  import { isPanelVisible, onPanelVisible } from '../../lib/ipc/panel';
  import { getSettings, onSettings } from '../../lib/ipc/settings';
  import {
    isOverlayVisible,
    onCaption,
    onOverlayVisible,
    type Caption,
  } from '../../lib/ipc/stage';
  import {
    fallbackVoiceToBidi,
    onVoiceAudioOut,
    onVoiceCommand,
    onVoiceDataSend,
    relayVoiceEvent,
    reportVoiceLevels,
  } from '../../lib/ipc/voice';
  import { ORB_CENTER_Y } from '../../lib/orb/layout';
  import { createOrbRenderer, type OrbRenderer } from '../../lib/orb/renderer';

  // A finished line stays long enough to be read.
  const captionTime = (text: string) => Math.min(14000, Math.max(4500, text.length * 65));

  let canvas: HTMLCanvasElement | undefined = $state();
  let orbState = $state<OrbState>('idle');
  let webglFailed = $state(false);
  let caption = $state<Caption | null>(null);
  let panelOpen = $state(false);
  let overlayShown = $state(true);
  let action = $state<string | null>(null);

  onMount(() => {
    let renderer: OrbRenderer | undefined;
    try {
      if (canvas) renderer = createOrbRenderer(canvas);
    } catch (error) {
      webglFailed = true;
      log('error', `orb renderer: ${String(error)}`);
    }

    let actionTimer: ReturnType<typeof setTimeout> | undefined;
    let captionTimer: ReturnType<typeof setTimeout> | undefined;
    const clearCaptionTimer = () => {
      if (captionTimer !== undefined) {
        clearTimeout(captionTimer);
        captionTimer = undefined;
      }
    };

    const applyCaption = (next: Caption | null) => {
      clearCaptionTimer();
      caption = next;
      if (next?.final) {
        captionTimer = setTimeout(() => {
          caption = null;
          captionTimer = undefined;
        }, captionTime(next.text));
      }
    };

    const applyState = (next: OrbState) => {
      orbState = next;
      renderer?.setState(next);
    };

    const applyOverlayVisible = (visible: boolean) => {
      overlayShown = visible;
      renderer?.setPaused(!visible);
    };

    const audio = new LiveAudioController();
    // Warm up Chromium/Windows OneCore voice list so Turkish voices (Emel/Ahmet/Tolga) are ready.
    if (typeof window !== 'undefined' && 'speechSynthesis' in window) {
      try {
        window.speechSynthesis.getVoices();
      } catch {
        // Ignore in headless environments.
      }
    }
    // The core decides how the conversation goes on (another way, or a message to the user).
    const voiceFailed = (error: unknown) => {
      const message = formatVoiceError(error);
      log('error', `voice failed: ${message}`);
      void relayVoiceEvent(JSON.stringify({ event_type: 'local.failed', message }));
    };
    let localTtsWaveTimer: ReturnType<typeof setInterval> | undefined;
    let activeLocalTtsSeq = 0;

    const clearLocalTtsWave = () => {
      if (localTtsWaveTimer !== undefined) {
        clearInterval(localTtsWaveTimer);
        localTtsWaveTimer = undefined;
      }
    };

    const stopLocalTts = () => {
      activeLocalTtsSeq += 1;
      clearLocalTtsWave();
      if (typeof window !== 'undefined' && 'speechSynthesis' in window) {
        try {
          window.speechSynthesis.cancel();
        } catch {
          // Ignore synthesis cancel errors in headless labs.
        }
      }
      void reportVoiceLevels({ mic: 0, voice: 0, bands: [0, 0, 0] });
    };

    const pickLocalVoice = (lang: 'tr' | 'en'): SpeechSynthesisVoice | null => {
      if (typeof window === 'undefined' || !('speechSynthesis' in window)) return null;
      const voices = window.speechSynthesis.getVoices();
      const prefix = lang === 'tr' ? 'tr' : 'en';
      const matching = voices.filter((v) => v.lang.toLowerCase().startsWith(prefix));
      if (matching.length === 0) return null;
      const preferred =
        matching.find((v) => /natural|emel|ahmet/i.test(v.name)) ??
        matching.find((v) => /tolga/i.test(v.name)) ??
        matching[0];
      return preferred ?? null;
    };

    const splitTtsChunks = (text: string): string[] => {
      const chunks: string[] = [];
      const sentences = text.split(/(?<=[.!?])\s+/).filter((s) => s.trim().length > 0);
      let cur = '';
      for (const s of sentences) {
        if (cur.length + s.length + 1 <= 180) {
          cur = cur ? `${cur} ${s}` : s;
        } else {
          if (cur) chunks.push(cur);
          cur = s.length <= 200 ? s : s.slice(0, 200);
        }
      }
      if (cur) chunks.push(cur);
      return chunks.length > 0 ? chunks : [text.slice(0, 200)];
    };

    const speakLocalText = (text: string, lang: 'tr' | 'en', seq: number) => {
      stopLocalTts();
      const token = activeLocalTtsSeq;
      if (typeof window === 'undefined' || !('speechSynthesis' in window) || !text.trim()) {
        void relayVoiceEvent(JSON.stringify({ event_type: 'local.tts.done', seq }));
        return;
      }

      const chunks = splitTtsChunks(text.trim());
      const voice = pickLocalVoice(lang);
      const bcp47 = lang === 'tr' ? 'tr-TR' : 'en-US';
      let phase = 0;

      localTtsWaveTimer = setInterval(() => {
        if (token !== activeLocalTtsSeq) return;
        phase += 0.45;
        const low = 0.25 + 0.22 * Math.abs(Math.sin(phase));
        const mid = 0.3 + 0.35 * Math.abs(Math.sin(phase * 1.4 + 0.7));
        const high = 0.18 + 0.22 * Math.abs(Math.cos(phase * 1.9));
        void reportVoiceLevels({
          mic: 0,
          voice: Math.min(1, Math.max(low, mid, high)),
          bands: [low, mid, high],
        });
      }, 65);

      const finish = () => {
        if (token !== activeLocalTtsSeq) return;
        clearLocalTtsWave();
        void reportVoiceLevels({ mic: 0, voice: 0, bands: [0, 0, 0] });
        void relayVoiceEvent(JSON.stringify({ event_type: 'local.tts.done', seq }));
      };

      let idx = 0;
      const speakNext = () => {
        if (token !== activeLocalTtsSeq) return;
        if (idx >= chunks.length) {
          finish();
          return;
        }
        const utter = new SpeechSynthesisUtterance(chunks[idx++]!);
        utter.lang = bcp47;
        utter.rate = 1.05;
        if (voice) utter.voice = voice;
        utter.onend = () => speakNext();
        utter.onerror = (ev) => {
          log('warn', `local speechSynthesis error: ${ev.error ?? 'unknown'}`);
          finish();
        };
        try {
          window.speechSynthesis.speak(utter);
        } catch (err) {
          log('warn', `local speechSynthesis throw: ${formatVoiceError(err)}`);
          finish();
        }
      };

      speakNext();
    };

    let disposed = false;
    const stops: Array<() => void> = [];
    const keep = (stop: () => void) => {
      if (disposed) stop();
      else stops.push(stop);
    };

    void (async () => {
      keep(await onOrbState(applyState));
      keep(await onOrbHover((hovering) => renderer?.setHover(hovering)));
      keep(await onOrbLevels((levels) => renderer?.setLevels(levels)));
      keep(await onOverlayVisible(applyOverlayVisible));
      keep(await onPanelVisible((visible) => (panelOpen = visible)));
      keep(await onCaption(applyCaption));
      keep(
        await onVoiceCommand((cmd) => {
          if (cmd.action === 'stop') {
            stopLocalTts();
            void audio.stop();
          } else if (cmd.action === 'flush') {
            stopLocalTts();
            audio.flushPlayback();
          } else if (cmd.action === 'start') {
            if (cmd.mode === 'gemini_webrtc') {
              void audio.startWebRtc('events').catch(async (err) => {
                if (isMicrophoneError(err)) {
                  voiceFailed(err);
                  return;
                }
                log('warn', `WebRTC is not available: ${formatVoiceError(err)}`);
                try {
                  await fallbackVoiceToBidi();
                  await audio.startWorkletBridge();
                } catch (err2) {
                  voiceFailed(err2);
                }
              });
            } else if (cmd.mode === 'openai_webrtc') {
              void audio.startWebRtc('oai-events').catch(voiceFailed);
            } else if (cmd.mode === 'cascaded') {
              // Local cascaded mode captures directly in `--speech-worker` (WASAPI + seda-tiny)
              // and speaks via WebView2 speechSynthesis, so no AudioWorklet mic is needed.
              stopLocalTts();
              void audio.stop();
            } else {
              void audio.startWorkletBridge().catch(voiceFailed);
            }
          }
        }),
      );
      keep(
        await on<{ text: string; lang: 'tr' | 'en'; seq: number }>('voice:speak_local', (ev) => {
          speakLocalText(ev.text, ev.lang, ev.seq);
        }),
      );
      keep(await onVoiceAudioOut((ev) => audio.pushPlaybackPcm24k(ev.pcm24k_b64)));
      keep(await onVoiceDataSend((json) => audio.sendDataChannel(json)));
      keep(
        await on<string | null>('stage:action', (next) => {
          clearTimeout(actionTimer);
          action = next;
          // The next step or the end of the task replaces it; this is only the safety net.
          if (next) actionTimer = setTimeout(() => (action = null), 20000);
        }),
      );
      keep(
        await onSettings((settings) => {
          renderer?.setReducedMotion(settings.overlay.reduce_motion);
        }),
      );

      const [state, visible, panelVis, settings] = await Promise.all([
        currentOrbState(),
        isOverlayVisible(),
        isPanelVisible(),
        getSettings(),
      ]);
      if (disposed) return;
      renderer?.setReducedMotion(settings.overlay.reduce_motion);
      panelOpen = panelVis;
      applyOverlayVisible(visible);
      applyState(state);
    })().catch((error: unknown) => log('error', `stage start-up: ${String(error)}`));

    return () => {
      disposed = true;
      clearCaptionTimer();
      clearTimeout(actionTimer);
      stopLocalTts();
      void audio.stop();
      for (const stop of stops) stop();
      renderer?.dispose();
    };
  });

  const showCaption = $derived(overlayShown && !panelOpen && caption !== null && caption.text.trim().length > 0);
</script>

<main style:--orb-y="{ORB_CENTER_Y}px" style:--orb-color="var(--color-orb-{orbState})">
  <canvas bind:this={canvas} aria-hidden="true"></canvas>
  {#if webglFailed}
    <div class="fallback" aria-label={orbStateName(orbState)}></div>
  {/if}
  {#if action && overlayShown && !panelOpen}
    <div class="action" role="status">{action}</div>
  {/if}
  {#if showCaption && caption}
    <div class={['caption', caption.role, { partial: !caption.final }]} role="status" aria-live="polite">
      <span class="caption-text">{caption.text}</span>
    </div>
  {/if}
</main>

<style>
  main {
    position: relative;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
  }

  .fallback {
    position: absolute;
    top: var(--orb-y);
    left: 50%;
    width: 56px;
    height: 56px;
    border-radius: 50%;
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--orb-color) 90%, white) 0%,
      var(--orb-color) 52%,
      transparent 72%
    );
    transform: translate(-50%, -50%);
    transition: background var(--duration-slow) var(--ease-out-soft);
  }

  .caption {
    position: absolute;
    top: calc(var(--orb-y) + 52px);
    left: 50%;
    max-width: min(640px, calc(100% - 48px));
    padding: 8px 16px;
    border: 1px solid rgb(255 255 255 / 0.12);
    border-radius: 999px;
    background: rgb(11 13 20 / 0.84);
    box-shadow: 0 10px 28px rgb(0 0 0 / 0.5);
    color: var(--color-text);
    font-size: var(--text-body);
    line-height: 1.4;
    text-align: center;
    transform: translateX(-50%);
    transition: opacity var(--duration-base) var(--ease-out-soft);
  }

  .caption.user {
    border-color: rgb(79 216 255 / 0.28);
    color: var(--color-dim);
  }

  .caption.partial {
    opacity: 0.92;
  }

  .caption-text {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow-wrap: anywhere;
  }

  .action {
    position: absolute;
    top: calc(var(--orb-y) + 46px);
    left: 50%;
    padding: 4px 12px;
    border: 1px solid rgb(79 216 255 / 0.45);
    border-radius: 999px;
    background: rgb(11 13 20 / 0.88);
    color: var(--color-accent);
    font-size: var(--text-caption);
    transform: translateX(-50%);
  }
</style>
