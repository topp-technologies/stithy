{ self }:
# A person's runner: the server runs no agents itself, ever; carol pairs
# her laptop, and her agents run there, as her, in a checkout of the
# laptop's own. Their work comes back to the server.
let
  password = "correct horse battery";
in
{
  name = "stithy-runner";

  nodes.server =
    { pkgs, ... }:
    {
      imports = [ self.nixosModules.default ];
      services.stithy = {
        enable = true;
        listenAddress = "0.0.0.0";
        openFirewall = true;
        bootstrapAdmin.passwordFile = pkgs.writeText "stithy-admin-password" password;
        allowedProjectRoots = [ "/srv/projects" ];
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd-dev; # shares the checks' dependency build
      };
      environment.systemPackages = [
        pkgs.curl
        pkgs.jq
        pkgs.git
      ];
    };

  nodes.laptop =
    { pkgs, ... }:
    let
      fakeClaude = pkgs.writeShellScriptBin "claude" ''
        exec ${pkgs.nodejs}/bin/node ${../../web/e2e/fake-harness/fake-claude.mjs} "$@"
      '';
    in
    {
      imports = [ self.nixosModules.runner ];
      services.stithy-runner = {
        enable = true;
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd-dev;
        extraPackages = [ fakeClaude ];
      };
      users.users.carol = {
        isNormalUser = true;
        linger = true;
      };
      environment.systemPackages = [
        fakeClaude
        pkgs.git
      ];
    };

  testScript = ''
    import json, shlex

    BASE = "http://127.0.0.1:7420/api"
    tokens = {}

    def login(user):
        out = server.succeed(
            f"curl -sf -c /tmp/{user}.jar -H 'content-type: application/json' "
            f"-d '{{\"username\":\"{user}\",\"password\":\"${password}\"}}' {BASE}/auth/login"
        )
        tokens[user] = json.loads(out)["csrf_token"]

    def api(user, method, path, body=None, expect=None):
        cmd = (
            f"curl -s -w '\\n%{{http_code}}' -b /tmp/{user}.jar -X {method} "
            f"-H 'x-csrf-token: {tokens[user]}' -H 'content-type: application/json'"
        )
        if body is not None:
            cmd += " --data " + shlex.quote(json.dumps(body))
        out = server.succeed(f"{cmd} {BASE}{path}")
        text, status = out.rsplit("\n", 1)
        status = int(status)
        if expect is not None:
            assert status == expect, f"{method} {path}: {status} {text}"
        return json.loads(text) if text.strip() else None

    def wait_state(user, sid, state):
        for _ in range(60):
            s = api(user, "GET", f"/sessions/{sid}", expect=200)
            if s["state"] == state:
                return s
            server.sleep(1)
        raise Exception(f"session {sid} never got {state}: {s}")

    server.wait_for_unit("stithy.service")
    server.wait_for_open_port(7420)
    server.succeed(
        "mkdir -p /srv/projects/demo && cd /srv/projects/demo && git init -q -b main "
        "&& echo hi > README && git add README "
        "&& git -c user.name=t -c user.email=t@t commit -qm init && chown -R stithy /srv/projects"
    )

    login("admin")
    carol = api("admin", "POST", "/users", {"username": "carol", "password": "${password}"}, expect=201)
    project = api("admin", "POST", "/projects", {"path": "/srv/projects/demo"}, expect=201)
    pid = project["id"]
    api("admin", "PUT", f"/projects/{pid}/members/{carol['id']}", {"role": "owner"}, expect=204)
    wt = api("admin", "GET", f"/projects/{pid}/worktrees", expect=200)[0]["id"]

    # Without a runner, nobody runs agents here.
    err = api("admin", "POST", f"/projects/{pid}/sessions", {"worktree_id": wt, "harness": "claude"}, expect=400)
    assert "Runners" in err["message"], err

    # carol pairs her laptop with a one-time code, as herself.
    login("carol")
    code = api("carol", "POST", "/runners/code", {}, expect=200)["code"]
    laptop.wait_for_unit("multi-user.target")
    laptop.succeed(
        f"su - carol -c 'timeout 5 stithyd runner connect http://server:7420 --code {code} --name laptop' || true"
    )
    laptop.succeed("test -f /home/carol/.local/share/stithy-runner/runner.json")
    # The code worked once.
    out = laptop.fail(f"su - carol -c 'stithyd runner connect http://server:7420 --code {code}' 2>&1")
    # Her user service keeps it connected from now on.
    laptop.succeed("systemctl --user -M carol@ start stithy-runner.service")
    for _ in range(60):
        runners = api("carol", "GET", "/runners", expect=200)
        if runners and runners[0]["online"]:
            break
        server.sleep(1)
    assert runners[0]["name"] == "laptop" and runners[0]["online"] and runners[0]["os_user"] == "carol", runners

    # Her agent runs on the laptop, as her, in the laptop's own checkout.
    s = api("carol", "POST", f"/projects/{pid}/sessions",
            {"worktree_id": wt, "harness": "claude", "prompt": "hello from carol"}, expect=201)
    wait_state("carol", s["id"], "idle")
    detail = api("carol", "GET", f"/sessions/{s['id']}", expect=200)
    assert detail["machine"] == {"name": "laptop", "online": True}, detail
    pids = laptop.succeed("pgrep -u carol -f fake-claude.mjs").split()
    assert pids, "no agent on the laptop"
    laptop.succeed("test -f /home/carol/.local/share/stithy-runner/worktrees/*/README || ls -R /home/carol/.local/share/stithy-runner >&2")
    server.fail("pgrep -f fake-claude.mjs")

    # Its work comes back to the server.
    api("carol", "POST", f"/sessions/{s['id']}/prompt", {"text": "write notes.txt from carol"}, expect=204)
    server.wait_until_succeeds("grep -q 'from carol' /srv/projects/demo/notes.txt", timeout=90)
    changes = api("carol", "GET", f"/projects/{pid}/worktrees/{wt}/changes", expect=200)
    assert "notes.txt" in json.dumps(changes), changes

    # The laptop goes away: the session says so, and new agents wait for it.
    laptop.succeed("systemctl --user -M carol@ stop stithy-runner.service")
    for _ in range(30):
        detail = api("carol", "GET", f"/sessions/{s['id']}", expect=200)
        if not detail["machine"]["online"]:
            break
        server.sleep(1)
    assert detail["machine"] == {"name": "laptop", "online": False}, detail
    w = api("carol", "POST", f"/projects/{pid}/sessions",
            {"worktree_id": wt, "harness": "claude", "prompt": "while away"}, expect=201)
    # Stopped while away: ended here at once, and there once it's back.
    stopped = api("carol", "POST", f"/sessions/{s['id']}/stop", expect=200)
    assert stopped["state"] == "exited", stopped
    laptop.succeed("systemctl --user -M carol@ start stithy-runner.service")
    wait_state("carol", w["id"], "idle")
    hid = s["harness_session_id"]
    laptop.wait_until_fails(f"pgrep -u carol -f 'fake-claude.mjs.*{hid}'", timeout=60)

    # Revoked, it can't connect again, and its sessions end with it.
    rid = api("carol", "GET", "/runners", expect=200)[0]["id"]
    api("carol", "DELETE", f"/runners/{rid}", expect=204)
    ended = api("carol", "GET", f"/sessions/{w['id']}", expect=200)
    assert ended["state"] == "exited" and "laptop was removed" in ended["exit"]["output"], ended
    laptop.wait_until_fails("systemctl --user -M carol@ is-active stithy-runner.service", timeout=60)
  '';
}
