export function normalizeColorHex(value: unknown): string | undefined {
  if (value === undefined || value === null) return '#FFFFFF';
  const raw = String(value).trim();
  if (/^#[0-9a-fA-F]{6}$/.test(raw)) return raw.toUpperCase();
  if (/^#[0-9a-fA-F]{3}$/.test(raw)) {
    return `#${raw.slice(1).split('').map((channel) => channel + channel).join('').toUpperCase()}`;
  }

  const parts = raw.replace(/[(){}\[\]]/g, '').split(/[ ,]+/).filter(Boolean);
  if (parts.length !== 3 || parts.some((part) => !Number.isFinite(Number(part)))) return undefined;

  const numbers = parts.map(Number);
  const floatMode = parts.some((part) => part.includes('.')) || numbers.every((number) => number >= 0 && number <= 1);
  const bytes = numbers.map((number) => Math.max(0, Math.min(255, Math.round(floatMode ? number * 255 : number))));
  return `#${bytes.map((byte) => byte.toString(16).padStart(2, '0')).join('').toUpperCase()}`;
}
