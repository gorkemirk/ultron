//! AudioWorklet processor for 24 kHz 16-bit LE PCM assistant playback with instant barge-in flush
//! and 3-band energy metering for the orb shader.

class UltronPlaybackProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.queue = [];
    this.readIndex = 0;
    this.frameCount = 0;
    this.lowState = 0;
    this.highState = 0;

    this.port.onmessage = (event) => {
      const msg = event.data;
      if (!msg) return;
      if (msg.type === 'flush') {
        this.queue = [];
        this.readIndex = 0;
      } else if (msg.type === 'pcm' && msg.pcm) {
        this.queue.push(new Int16Array(msg.pcm));
      }
    };
  }

  process(_inputs, outputs) {
    const out = outputs[0] && outputs[0][0];
    if (!out) return true;

    let sumSq = 0;
    let lowSq = 0;
    let midSq = 0;
    let highSq = 0;

    for (let i = 0; i < out.length; i++) {
      let sample = 0;
      while (this.queue.length > 0 && this.readIndex >= this.queue[0].length) {
        this.queue.shift();
        this.readIndex = 0;
      }
      if (this.queue.length > 0) {
        sample = this.queue[0][this.readIndex++] / 32768;
      }
      out[i] = sample;

      // Lightweight 3-band split for orb frequency visualization.
      this.lowState += 0.08 * (sample - this.lowState);
      const high = sample - this.highState;
      this.highState = sample;
      const mid = sample - this.lowState - high * 0.5;

      sumSq += sample * sample;
      lowSq += this.lowState * this.lowState;
      midSq += mid * mid;
      highSq += high * high;
    }

    this.frameCount++;
    if (this.frameCount % 6 === 0) {
      const inv = 1 / out.length;
      const voice = Math.min(1, Math.sqrt(sumSq * inv) * 3.5);
      const bands = [
        Math.min(1, Math.sqrt(lowSq * inv) * 4.0),
        Math.min(1, Math.sqrt(midSq * inv) * 4.5),
        Math.min(1, Math.sqrt(highSq * inv) * 3.0),
      ];
      this.port.postMessage({ type: 'levels', voice, bands, queued: this.queue.length });
    }
    return true;
  }
}

registerProcessor('ultron-playback', UltronPlaybackProcessor);
