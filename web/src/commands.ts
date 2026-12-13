/** "42 s", "3 min 5 s", "1 h 2 min": how long a command ran (as the server says it). */
export function took(secs: number): string {
  if (secs < 60) return `${secs} s`;

  if (secs < 3600) return secs % 60 ? `${Math.floor(secs / 60)} min ${secs % 60} s` : `${secs / 60} min`;
  const m = Math.floor((secs % 3600) / 60);

  return m ? `${Math.floor(secs / 3600)} h ${m} min` : `${Math.floor(secs / 3600)} h`;
}
