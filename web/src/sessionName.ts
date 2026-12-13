/** "code-reviewer" → "Code reviewer". */
export const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).replaceAll("-", " ");

/**
 * What a session is called: a workflow names its sessions after the task, so on
 * the task's page and next to the task's name that says nothing, and its role
 * ("Committer") does. Other sessions keep their own titles.
 */
export function sessionName(s: { title: string; role?: string | null }, taskTitle: string | null | undefined): string {
  return s.role && taskTitle && s.title === taskTitle ? capitalize(s.role) : s.title;
}
