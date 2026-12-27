<script lang="ts">
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Button from './Button.svelte';
  import type { IconName } from './icons';

  interface Props extends Omit<HTMLButtonAttributes, 'children' | 'title' | 'aria-label'> {
    icon: IconName;
    /** The button's name for assistive technology, also shown as the tooltip. Required. */
    label: string;
    variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
    size?: 'sm' | 'md';
    /**
     * For a button that switches something on and off: sets `aria-pressed` and lights the
     * button while it is on. Leave it out for a button that simply does something.
     */
    pressed?: boolean;
    loading?: boolean;
    /** The <button> element, for `bind:element`. */
    element?: HTMLButtonElement;
  }

  let {
    icon,
    label,
    variant = 'ghost',
    size = 'md',
    pressed,
    loading = false,
    element = $bindable(),
    ...rest
  }: Props = $props();
</script>

<Button
  {...rest}
  bind:element
  {variant}
  {size}
  {icon}
  {loading}
  square
  title={label}
  aria-label={label}
  aria-pressed={pressed}
/>
