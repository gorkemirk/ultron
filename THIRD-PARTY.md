# Third-party components

The Ultron exe contains, besides the Rust crates listed in `Cargo.lock` and the npm packages
listed in `package-lock.json` (each under its own licence):

| Component | Licence | Source |
|---|---|---|
| Turkish speech model `seda-v0.2-tiny` by atasoglu (c16 export and `tokens.txt`, unchanged) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) | https://huggingface.co/atasoglu/seda-v0.2-tiny |
| sherpa-onnx (statically linked, with ONNX Runtime, MIT) | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx |
| Silero VAD v6 (`silero_vad.onnx`, unchanged) | MIT, text below | https://github.com/snakers4/silero-vad |

## Silero VAD

MIT License

Copyright (c) 2020-present Silero Team

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
