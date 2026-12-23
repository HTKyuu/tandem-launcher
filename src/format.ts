const MB = 1024 * 1024;

/** `349 MB` or `1.4 GB`, counted as in Task Manager. */
export function bytes(count: number): string {
  const mb = Math.round(count / MB);
  return mb < 1000 ? `${mb} MB` : `${(count / MB / 1024).toFixed(1)} GB`;
}

/** `0 %`, `2.5 %` or `13 %`. */
export function percent(value: number): string {
  const isSmall = value > 0 && value < 9.95;
  return `${isSmall ? value.toFixed(1) : Math.round(value)} %`;
}
