import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const gitEnv = {
  ...process.env,
  GIT_AUTHOR_NAME: "Sam Tester",
  GIT_AUTHOR_EMAIL: "sam@example.com",
  GIT_COMMITTER_NAME: "Sam Tester",
  GIT_COMMITTER_EMAIL: "sam@example.com",
};

export function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, env: gitEnv, encoding: "utf8" });
}

/** A small git repository with one commit on `main`. Returns its path. */
export function makeRepo(root: string, name: string): string {
  const dir = join(root, name);
  mkdirSync(dir, { recursive: true });
  git(dir, "init", "-q", "-b", "main");
  writeFileSync(join(dir, "README.md"), `# ${name}\n\nA test project.\n`);
  writeFileSync(join(dir, "greet.py"), 'def greet(name):\n    return f"Hello, {name}!"\n');
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "Initial commit");

  return dir;
}
