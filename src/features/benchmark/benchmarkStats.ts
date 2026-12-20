export function timingSummary(values: number[]): string {
  if (!values.length) return "unavailable";
  const average = values.reduce((sum, value) => sum + value, 0) / values.length;
  return `${Math.min(...values).toFixed(0)}/${average.toFixed(0)}/${Math.max(...values).toFixed(0)}`;
}
