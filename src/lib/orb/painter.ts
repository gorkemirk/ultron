import type { OrbBox } from './box';
import type { OrbFrame } from './model';
import {
  FRAGMENT_SHADER,
  FRAME_SCALARS,
  FRAME_VECTORS,
  uniformName,
  VERTEX_SHADER,
} from './shader';

/**
 * The WebGL side of the orb, and nothing else: it compiles the shader and draws the frame it
 * is handed, inside the box it is handed. It decides nothing.
 */
export interface OrbPainter {
  /** Draws one frame. `detail` is the quality level's: 1 full, 0 cheap. */
  draw(frame: OrbFrame, box: OrbBox, detail: number): void;
  /** Builds the program again. A restored context has lost everything it owned. */
  rebuild(): void;
  /** Deletes the program. */
  dispose(): void;
}

type Locations = Map<string, WebGLUniformLocation | null>;

function compile(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) throw new Error('WebGL: could not create a shader');
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const info = gl.getShaderInfoLog(shader);
    gl.deleteShader(shader);
    throw new Error(`WebGL: shader did not compile: ${info}`);
  }
  return shader;
}

function link(gl: WebGL2RenderingContext): WebGLProgram {
  const program = gl.createProgram();
  if (!program) throw new Error('WebGL: could not create a program');
  const vertex = compile(gl, gl.VERTEX_SHADER, VERTEX_SHADER);
  let fragment: WebGLShader;
  try {
    fragment = compile(gl, gl.FRAGMENT_SHADER, FRAGMENT_SHADER);
  } catch (error) {
    gl.deleteShader(vertex);
    gl.deleteProgram(program);
    throw error;
  }
  gl.attachShader(program, vertex);
  gl.attachShader(program, fragment);
  gl.linkProgram(program);
  // The program keeps what it needs of them.
  gl.deleteShader(vertex);
  gl.deleteShader(fragment);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    const info = gl.getProgramInfoLog(program);
    gl.deleteProgram(program);
    throw new Error(`WebGL: program did not link: ${info}`);
  }
  return program;
}

function locate(gl: WebGL2RenderingContext, program: WebGLProgram): Locations {
  const locations: Locations = new Map();
  for (const field of [...FRAME_SCALARS, ...FRAME_VECTORS, 'center', 'scale', 'height', 'detail']) {
    locations.set(field, gl.getUniformLocation(program, uniformName(field)));
  }
  return locations;
}

/** Throws if the shader does not compile on this machine; the caller falls back to CSS. */
export function createOrbPainter(gl: WebGL2RenderingContext): OrbPainter {
  if (gl.isContextLost()) throw new Error('WebGL: the context is lost');
  let program = link(gl);
  let locations = locate(gl, program);

  // A uniform the compiler removed has no location; WebGL ignores a value sent to `null`.
  const at = (field: string) => locations.get(field) ?? null;

  return {
    draw(frame, box, detail) {
      // Whatever the last frame left is gone or stale: start from nothing, everywhere.
      gl.disable(gl.SCISSOR_TEST);
      gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      if (box.width <= 0 || box.height <= 0) return;

      // Only the orb's box is shaded. The shader writes finished premultiplied pixels.
      gl.enable(gl.SCISSOR_TEST);
      gl.scissor(box.x, box.y, box.width, box.height);
      gl.disable(gl.BLEND);
      gl.disable(gl.DEPTH_TEST);
      gl.useProgram(program);

      gl.uniform2f(at('center'), box.centerX + frame.shakeX * box.scale, box.centerY);
      gl.uniform1f(at('scale'), box.scale);
      gl.uniform1f(at('height'), box.bufferHeight);
      gl.uniform1f(at('detail'), detail);
      for (const field of FRAME_SCALARS) gl.uniform1f(at(field), frame[field]);
      for (const field of FRAME_VECTORS) {
        const value = frame[field];
        if (value.length === 2) gl.uniform2fv(at(field), value);
        else gl.uniform3fv(at(field), value);
      }

      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
    rebuild() {
      program = link(gl);
      locations = locate(gl, program);
    },
    dispose() {
      gl.deleteProgram(program);
    },
  };
}
