import { call, on, type Unlisten } from './core';
import type { OrbLevels } from './orb';

export interface VoiceStartResult {
  mode: 'gemini_webrtc' | 'openai_webrtc' | 'gemini_bidi' | 'cascaded';
  model: string;
}

export interface WebRtcNegotiation {
  session_id: string;
  answer_sdp: string;
  model: string;
  data_channel_label: string;
}

export interface VoiceCommandEvent {
  action: 'start' | 'stop' | 'flush';
  mode?: VoiceStartResult['mode'];
}

export interface VoiceAudioOutEvent {
  pcm24k_b64: string;
}

/** Command `voice_negotiate_webrtc`: Rust proxies SDP offer with the stored API key. */
export function negotiateVoiceWebRtc(offerSdp: string): Promise<WebRtcNegotiation> {
  return call<WebRtcNegotiation>('voice_negotiate_webrtc', { offerSdp });
}

/** Command `voice_start`: opens a voice session (WebRTC, Bidi WS, or cascaded). */
export function startVoiceSession(): Promise<VoiceStartResult> {
  return call<VoiceStartResult>('voice_start');
}

/** Command `voice_stop`: ends the active voice session immediately. */
export function stopVoiceSession(): Promise<void> {
  return call<void>('voice_stop');
}

/** Command `voice_fallback_bidi`: switches to Gemini BidiGenerateContent WS when WebRTC fails. */
export function fallbackVoiceToBidi(): Promise<void> {
  return call<void>('voice_fallback_bidi');
}

/** Command `voice_push_pcm`: streams 16 kHz PCM16 base64 from WebView capture to Rust Bidi/STT. */
export function pushVoicePcm(pcm16kB64: string, rms: number): Promise<void> {
  return call<void>('voice_push_pcm', { pcm16kB64, rms });
}

/** Command `voice_report_levels`: pushes WebRTC AnalyserNode levels to the orb. */
export function reportVoiceLevels(levels: OrbLevels): Promise<void> {
  return call<void>('voice_report_levels', { levels });
}

/** Command `voice_relay_event`: relays DataChannel JSON (transcripts, tool calls, barge-in) to Rust. */
export function relayVoiceEvent(eventJson: string): Promise<void> {
  return call<void>('voice_relay_event', { eventJson });
}

export function onVoiceCommand(handler: (cmd: VoiceCommandEvent) => void): Promise<Unlisten> {
  return on<VoiceCommandEvent>('voice:command', handler);
}

export function onVoiceAudioOut(handler: (ev: VoiceAudioOutEvent) => void): Promise<Unlisten> {
  return on<VoiceAudioOutEvent>('voice:audio_out', handler);
}

export function onVoiceDataSend(handler: (json: string) => void): Promise<Unlisten> {
  return on<string>('voice:data_send', handler);
}
