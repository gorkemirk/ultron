<script lang="ts">
  import type { HTMLTextareaAttributes } from 'svelte/elements';
  import { fieldNaming, useField } from './field';

  interface Props extends Omit<HTMLTextareaAttributes, 'value' | 'rows' | 'children'> {
    /** Bindable. */
    value?: string;
    /** The height of the empty box, in lines of text. */
    minRows?: number;
    /** The box grows with its content up to this many lines, then scrolls. */
    maxRows?: number;
    /**
     * `field` draws its own border and background. `bare` draws nothing, for a text box that
     * lives inside a frame you draw yourself (the panel's composer, next to its send button).
     */
    variant?: 'field' | 'bare';
    /** Marks the content as wrong: a red border and `aria-invalid`. */
    invalid?: boolean;
    /** The box's name when it is not inside a Row (a Row names it by itself). */
    label?: string;
    /** The <textarea> element, for `bind:element`. */
    element?: HTMLTextAreaElement;
  }

  let {
    value = $bindable(''),
    minRows = 1,
    maxRows = 6,
    variant = 'field',
    invalid = false,
    label,
    disabled = false,
    // Off unless asked for: red squiggles under every Turkish word are noise.
    spellcheck = false,
    class: className,
    element = $bindable(),
    'aria-labelledby': labelledby,
    'aria-describedby': describedby,
    ...rest
  }: Props = $props();

  const field = useField();
  const naming = $derived(
    fieldNaming(field, {
      label,
      labelledby: labelledby ?? undefined,
      describedby: describedby ?? undefined,
    }),
  );

  /** Puts the keyboard focus in the box. */
  export function focus(options?: FocusOptions): void {
    element?.focus(options);
  }

  // `field-sizing: content` makes the box follow its text with no code at all. The WebView has
  // had it since Chromium 123; the measuring below only runs where it is missing.
  const sizesItself = typeof CSS !== 'undefined' && CSS.supports('field-sizing', 'content');

  $effect(() => {
    // Read `value` so that this runs again on every change, whoever made it.
    void value;
    if (sizesItself || !element) return;
    element.style.height = 'auto';
    element.style.height = `${element.scrollHeight}px`;
  });
</script>

<!-- A <label>, so that a click on the frame's padding lands in the text box. -->
<label
  class={['area', variant, { invalid, disabled: disabled === true }, className]}
  style:--min-rows={minRows}
  style:--max-rows={maxRows}
>
  <textarea
    {...rest}
    bind:this={element}
    bind:value
    rows={minRows}
    {disabled}
    {spellcheck}
    aria-invalid={invalid ? 'true' : undefined}
    aria-label={naming.label}
    aria-labelledby={naming.labelledby}
    aria-describedby={naming.describedby}
  ></textarea>
</label>

<style>
  .area {
    --pad-y: 6px;
    --pad-x: 10px;
    display: flex;
    min-width: 0;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    background-color: rgb(0 0 0 / 0.28);
    color: var(--color-text);
    cursor: text;
    transition-property: background-color, border-color, box-shadow;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  /* Still 6 px above and below: one line is then as high as a button (32 px) beside it. */
  .area.bare {
    --pad-x: 0px;
    border: 0;
    border-radius: 0;
    background-color: transparent;
  }

  textarea {
    display: block;
    flex: 1 1 auto;
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    /* One line of text is `1lh`; the limits are whole lines plus the padding. */
    min-height: calc(var(--min-rows) * 1lh + 2 * var(--pad-y));
    max-height: calc(var(--max-rows) * 1lh + 2 * var(--pad-y));
    padding: var(--pad-y) var(--pad-x);
    overflow-x: hidden;
    overflow-y: auto;
    border: 0;
    outline: none;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: var(--text-body);
    line-height: 1.45;
    overflow-wrap: anywhere;
    resize: none;
    field-sizing: content;
  }

  textarea::placeholder {
    color: var(--color-faint);
    opacity: 1;
  }

  /* Same weight, so the order is the priority: hover, invalid, focus, disabled. */
  .area.field:hover {
    border-color: rgb(255 255 255 / 0.28);
  }

  .area.field.invalid {
    border-color: rgb(255 90 106 / 0.7);
  }

  .area.field:focus-within {
    border-color: var(--color-focus);
    box-shadow: 0 0 0 3px rgb(79 216 255 / 0.2);
  }

  .area.field.invalid:focus-within {
    border-color: var(--color-danger);
    box-shadow: 0 0 0 3px rgb(255 90 106 / 0.22);
  }

  .area.disabled {
    opacity: 0.4;
    cursor: default;
  }

  .area.field.disabled {
    border-color: var(--color-line-strong);
  }
</style>
