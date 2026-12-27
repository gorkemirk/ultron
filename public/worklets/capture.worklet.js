//! AudioWorklet processor for 16 kHz mono 16-bit LE PCM microphone capture + RMS metering.
//! Served as a static same-origin asset (`/worklets/capture.worklet.js`) per S4 spike finding:
//! `blob:` AudioWorklet URLs are blocked under Tauri's custom protocol CSP.

class UltronCaptureProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.targetRate = (options && options.processorOptions && options.processorOptions.targetRate) || 16000;
    this.ratio = sampleRate / this.targetRate;
    this.phase = 0;
    this.outChunkSamples = Math.round(this.targetRate * 0.02); // 20 ms = 320 samples
    this.buffer = new Int16Array(this.outChunkSamples);
    this.offset = 0;
    this.muted = false;

    this.port.onmessage = (event) => {
      if (event.data && typeof event.data.muted === 'boolean') {
        this.muted = event.data.muted;
      }
    };
  }

  process(inputs) {
    const input = inputs[0];
    if (!input || !input[0]) return true;
    const channel = input[0];
    if (this.muted) {
      return true;
    }

    let sumSq = 0;
    for (let i = 0; i < channel.length; i++) {
      const s = channel[i];
      sumSq += s * s;
    }
    const rms = Math.min(1, Math.sqrt(sumSq / channel.length) * 3.2);

    // Simple linear resampling to 16 kHz.
    while (this.phase < channel.length) {
      const idx = Math.floor(this.phase);
      const frac = this.phase - idx;
      const a = channel[idx] || 0;
      const b = channel[Math.min(idx + 1, channel.length - 1)] || a;
      const sample = Math.max(-1, Math.min(1, a + (b - a) * frac));
      this.buffer[this.offset++] = sample < 0 ? sample * 0x8000 : sample * 0x7fff;
      this.phase += this.ratio;

      if (this.offset >= this.outChunkSamples) {
        const copy = new Int16Array(this.buffer);
        this.port.postMessage({ type: 'pcm', pcm: copy.buffer, rms }, [copy.buffer]);
        this.offset = 0;
      }
    }
    this.phase -= channel.length;
    return true;
  }
}

registerProcessor('ultron-capture', UltronCaptureProcessor);
