const UNITS = ["bytes", "KB", "MB", "GB", "TB", "PB"];

/** Windows-style sizes: 1 KB is 1024 bytes, so numbers match File Explorer. */
export function bytes(n: number): string {
  const sign = n < 0 ? "−" : "";
  let v = Math.abs(n);
  let u = 0;
  while (v >= 1024 && u < UNITS.length - 1) {
    v /= 1024;
    u++;
  }
  const digits = u === 0 || v >= 100 ? 0 : v >= 10 ? 1 : 2;
  return `${sign}${v.toFixed(digits)} ${u === 0 && v === 1 ? "byte" : UNITS[u]}`;
}

export const count = (n: number) => n.toLocaleString();
export const plural = (n: number, one: string, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;
export const date = (ms: number) => new Date(ms).toLocaleDateString(undefined, { dateStyle: "medium" });
export const dateTime = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

export function duration(ms: number): string {
  if (ms < 1000) return "under a second";
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`;
}
