export function wrapPopoverIndex(current: number, delta: number, length: number): number {
  if (length <= 0) return 0;
  const normalized = ((current % length) + length) % length;
  return (((normalized + delta) % length) + length) % length;
}

export interface CustomAmountValidation {
  valid: boolean;
  value?: number;
  error?: string;
}

export function validatePositiveCustomAmount(raw: string): CustomAmountValidation {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { valid: true, value: undefined };
  }
  const num = Number(trimmed);
  if (!Number.isFinite(num) || num <= 0) {
    return { valid: false, error: "自定义天数/数量必须为大于 0 的正数" };
  }
  return { valid: true, value: num };
}
