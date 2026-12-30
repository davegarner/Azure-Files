/** "report.txt" as of a time -> "report (2024-01-02 03.04).txt", in local time. */
export function versionFileName(name: string, ms: number | null): string {
  if (ms === null) return name;
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, "0");
  const when = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}.${two(d.getMinutes())}`;
  const dot = name.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  return `${stem} (${when})${ext}`;
}
