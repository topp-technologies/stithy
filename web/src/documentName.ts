/** A task document's name as people read it: "pull_request" → "Pull request text", "plan" → "Plan". */
export function documentName(name: string): string {
  if (name === "pull_request") return "Pull request text";
  const words = name.replaceAll(/[_-]/g, " ");

  return words.charAt(0).toUpperCase() + words.slice(1);
}
