import { log } from '../ipc/log';
import type { OrbLevels } from '../ipc/orb';
import {
  negotiateVoiceWebRtc,
  pushVoicePcm,
  relayVoiceEvent,
  reportVoiceLevels,
} from '../ipc/voice';

const textDecoder = new TextDecoder();

export function formatVoiceError(error: unknown): string {
  if (error instanceof Error) {
    return error.message ? `${error.name}: ${error.message}` : error.name;
  }
  if (typeof error === 'object' && error !== null) {
    const obj = error as { code?: unknown; message?: unknown };
    if (typeof obj.message === 'string' && obj.message.length > 0) {
      return typeof obj.code === 'string' ? `[${obj.code}] ${obj.message}` : obj.message;
    }
    try {
      return JSON.stringify(error);
    } catch {
      return String(error);
    }
  }
  return String(error);
}

/** The microphone is missing, taken or not allowed: no other connection would help. */
export function isMicrophoneError(error: unknown): boolean {
  return (
    error instanceof DOMException &&
    ['NotAllowedError', 'NotFoundError', 'NotReadableError'].includes(error.name)
  );
}

/**
 * WebView2 live voice media engine: owns `getUserMedia` (Chromium system-loopback AEC for clean
 * barge-in on speakers) + WebRTC peer connection OR AudioWorklet 16k/24k PCM bridge.
 *
 * API keys never enter this module: SDP offers are sent to Rust via `negotiateVoiceWebRtc`.
 */
export class LiveAudioController {
  private pc: RTCPeerConnection | null = null;
  private dc: RTCDataChannel | null = null;
  private pendingSends: string[] = [];
  private micStream: MediaStream | null = null;
  private audioCtx: AudioContext | null = null;
  private remoteAudioEl: HTMLAudioElement | null = null;
  private playbackNode: AudioWorkletNode | null = null;
  private captureNode: AudioWorkletNode | null = null;
  private levelTimer: ReturnType<typeof setInterval> | null = null;
  private active = false;

  get isActive(): boolean {
    return this.active;
  }

  private bindDataChannel(dc: RTCDataChannel): void {
    this.dc = dc;
    dc.binaryType = 'arraybuffer';
    dc.onopen = () => {
      log('info', `WebRTC DataChannel opened: label=${dc.label}`);
      while (this.pendingSends.length > 0 && dc.readyState === 'open') {
        const msg = this.pendingSends.shift();
        if (msg) this.safeSend(dc, msg);
      }
    };
    dc.onerror = (ev) => {
      log('warn', `WebRTC DataChannel error (${dc.label}): ${String(ev)}`);
    };
    dc.onmessage = (event) => {
      void this.handleChannelMessage(event.data);
    };
    dc.onclose = () => {
      log('info', `WebRTC DataChannel closed: label=${dc.label}`);
      if (this.active && this.dc === dc) {
        void this.stop();
        void relayVoiceEvent(
          JSON.stringify({ event_type: 'local.failed', message: 'the connection closed' }),
        );
      }
    };
  }

  private async handleChannelMessage(data: unknown): Promise<void> {
    try {
      let text: string;
      if (typeof data === 'string') {
        text = data;
      } else if (data instanceof ArrayBuffer) {
        text = textDecoder.decode(data);
      } else if (data instanceof Blob) {
        text = await data.text();
      } else if (ArrayBuffer.isView(data)) {
        text = textDecoder.decode(data);
      } else {
        log('warn', `WebRTC DataChannel unexpected payload type: ${typeof data}`);
        return;
      }
      if (text.length > 0) {
        await relayVoiceEvent(text);
      }
    } catch (error) {
      log('warn', `WebRTC DataChannel message relay failed: ${String(error)}`);
    }
  }

  private safeSend(dc: RTCDataChannel, json: string): void {
    try {
      dc.send(json);
    } catch (error) {
      log('error', `WebRTC DataChannel send failed (${json.length} bytes): ${String(error)}`);
    }
  }

  async startWebRtc(dataChannelLabel: 'events' | 'oai-events'): Promise<void> {
    await this.stop();
    this.active = true;
    try {
      this.micStream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          channelCount: 1,
        },
        video: false,
      });

      const pc = new RTCPeerConnection();
      this.pc = pc;

      pc.onconnectionstatechange = () => {
        log('info', `WebRTC connectionState=${pc.connectionState}`);
      };
      pc.ondatachannel = (event) => {
        log('info', `WebRTC remote DataChannel received: label=${event.channel.label}`);
        this.bindDataChannel(event.channel);
      };

      for (const track of this.micStream.getAudioTracks()) {
        pc.addTrack(track, this.micStream);
      }

      const dc = pc.createDataChannel(dataChannelLabel);
      this.bindDataChannel(dc);

      const remoteStream = new MediaStream();
      pc.ontrack = (event) => {
        for (const track of event.streams[0]?.getTracks() ?? [event.track]) {
          remoteStream.addTrack(track);
        }
        if (!this.remoteAudioEl) {
          const audio = document.createElement('audio');
          audio.autoplay = true;
          audio.srcObject = remoteStream;
          this.remoteAudioEl = audio;
          void audio.play().catch((err) => log('warn', `remote audio play: ${String(err)}`));
        }
        this.startAnalyserMeters(this.micStream!, remoteStream);
      };

      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);
      if (!offer.sdp) throw new Error('WebRTC offer SDP is empty');

      const negotiated = await negotiateVoiceWebRtc(offer.sdp);
      if (!this.active || this.pc !== pc || pc.signalingState === 'closed') {
        return;
      }
      await pc.setRemoteDescription({ type: 'answer', sdp: negotiated.answer_sdp });
    } catch (error) {
      log('error', `WebRTC voice start failed: ${formatVoiceError(error)}`);
      await this.stop();
      throw error;
    }
  }

  async startWorkletBridge(): Promise<void> {
    await this.stop();
    this.active = true;
    try {
      this.micStream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          channelCount: 1,
        },
        video: false,
      });

      const ctx = new AudioContext({ sampleRate: 24000 });
      this.audioCtx = ctx;
      await ctx.audioWorklet.addModule('/worklets/capture.worklet.js');
      await ctx.audioWorklet.addModule('/worklets/playback.worklet.js');
      if (!this.active) {
        await this.stop();
        return;
      }

      const source = ctx.createMediaStreamSource(this.micStream);
      const capture = new AudioWorkletNode(ctx, 'ultron-capture', {
        processorOptions: { targetRate: 16000 },
      });
      this.captureNode = capture;
      capture.port.onmessage = (event) => {
        const msg = event.data as { type?: string; pcm?: ArrayBuffer; rms?: number };
        if (msg.type === 'pcm' && msg.pcm) {
          void pushVoicePcm(arrayBufferToBase64(msg.pcm), msg.rms ?? 0);
        }
      };
      source.connect(capture);

      const playback = new AudioWorkletNode(ctx, 'ultron-playback');
      this.playbackNode = playback;
      playback.port.onmessage = (event) => {
        const msg = event.data as {
          type?: string;
          voice?: number;
          bands?: [number, number, number];
        };
        if (msg.type === 'levels') {
          void reportVoiceLevels({
            mic: 0,
            voice: msg.voice ?? 0,
            bands: msg.bands ?? [0, 0, 0],
          });
        }
      };
      playback.connect(ctx.destination);
    } catch (error) {
      log('error', `AudioWorklet voice start failed: ${formatVoiceError(error)}`);
      await this.stop();
      throw error;
    }
  }

  pushPlaybackPcm24k(base64Pcm: string): void {
    if (!this.playbackNode) return;
    const buf = base64ToArrayBuffer(base64Pcm);
    this.playbackNode.port.postMessage({ type: 'pcm', pcm: buf }, [buf]);
  }

  flushPlayback(): void {
    this.playbackNode?.port.postMessage({ type: 'flush' });
  }

  sendDataChannel(json: string): void {
    if (!this.dc) {
      log('warn', `WebRTC DataChannel not ready; queuing ${json.length} bytes`);
      this.pendingSends.push(json);
      return;
    }
    if (this.dc.readyState === 'open') {
      this.safeSend(this.dc, json);
    } else if (this.dc.readyState === 'connecting') {
      this.pendingSends.push(json);
    } else {
      log('warn', `WebRTC DataChannel state=${this.dc.readyState}; dropped ${json.length} bytes`);
    }
  }

  async stop(): Promise<void> {
    this.active = false;
    this.pendingSends = [];
    if (this.levelTimer !== null) {
      clearInterval(this.levelTimer);
      this.levelTimer = null;
    }
    this.dc?.close();
    this.dc = null;
    this.pc?.close();
    this.pc = null;
    this.captureNode?.disconnect();
    this.captureNode = null;
    this.playbackNode?.disconnect();
    this.playbackNode = null;
    if (this.audioCtx) {
      await this.audioCtx.close().catch(() => {});
      this.audioCtx = null;
    }
    if (this.remoteAudioEl) {
      this.remoteAudioEl.pause();
      this.remoteAudioEl.srcObject = null;
      this.remoteAudioEl = null;
    }
    for (const track of this.micStream?.getTracks() ?? []) {
      track.stop();
    }
    this.micStream = null;
  }

  private startAnalyserMeters(local: MediaStream, remote: MediaStream): void {
    if (this.levelTimer !== null) return;
    const ctx = new AudioContext();
    this.audioCtx = ctx;

    const localAnalyser = ctx.createAnalyser();
    localAnalyser.fftSize = 256;
    ctx.createMediaStreamSource(local).connect(localAnalyser);

    const remoteAnalyser = ctx.createAnalyser();
    remoteAnalyser.fftSize = 256;
    ctx.createMediaStreamSource(remote).connect(remoteAnalyser);

    const localBins = new Uint8Array(localAnalyser.frequencyBinCount);
    const remoteBins = new Uint8Array(remoteAnalyser.frequencyBinCount);

    this.levelTimer = setInterval(() => {
      localAnalyser.getByteFrequencyData(localBins);
      remoteAnalyser.getByteFrequencyData(remoteBins);

      const mic = avgNorm(localBins, 0, localBins.length);
      const low = avgNorm(remoteBins, 1, 8);
      const mid = avgNorm(remoteBins, 8, 28);
      const high = avgNorm(remoteBins, 28, 72);
      const voice = Math.min(1, Math.max(low, mid, high));
      const levels: OrbLevels = { mic, voice, bands: [low, mid, high] };
      void reportVoiceLevels(levels);
    }, 33);
  }
}

function avgNorm(bins: Uint8Array, start: number, end: number): number {
  let sum = 0;
  const hi = Math.min(end, bins.length);
  for (let i = start; i < hi; i++) sum += bins[i] ?? 0;
  const count = Math.max(1, hi - start);
  return Math.min(1, (sum / count / 255) * 1.8);
}

function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = '';
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i] ?? 0);
  }
  return btoa(binary);
}

function base64ToArrayBuffer(b64: string): ArrayBuffer {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes.buffer;
}
