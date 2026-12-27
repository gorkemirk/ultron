import type { IconName } from './icons';

/** One choice of a Select. `label` is what the user reads: pass it through `t(...)`. */
export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  disabled?: boolean;
}

/** One choice of a Segmented control. */
export interface SegmentedOption<T extends string = string> extends SelectOption<T> {
  /** Drawn before the label. */
  icon?: IconName;
}
