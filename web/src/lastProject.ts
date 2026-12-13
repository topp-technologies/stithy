const KEY = "stithy.lastProject";

export function getLastProject(): string | null {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

export function setLastProject(id: string) {
  try {
    localStorage.setItem(KEY, id);
  } catch {
    // Storage may be unavailable (private mode); remembering is only a convenience.
  }
}
