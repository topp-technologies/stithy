//! The guide for agents that build plugins: what an agent needs that the
//! docs don't say, then the docs' part on views and their page "Writing a
//! plugin" themselves, so the two can't drift apart.

use std::sync::LazyLock;

const DOCS: &str = include_str!("../../../../../docs/plugins.md");
const WRITING: &str = include_str!("../../../../../docs/writing-plugins.md");
pub const WIT: &str = include_str!("../../../../plugin-host/wit/plugin.wit");

const PREFACE: &str = "\
# Building a Stithy plugin

You develop a plugin of a plugin collection: a git repository of plugins,
one folder each, with `stithy-plugin.toml` at the folder's root. Stithy
told you which plugin. Stay inside its folder unless asked otherwise.

- **Views alone need no compiler.** A plugin that shows things or works on
  Stithy's data through its API (a graph of the tasks, a calendar, a
  report) is a manifest with `[[views]]` and a `view/` folder of HTML,
  CSS and JavaScript, with no `plugin.wasm`. Prefer that whenever views
  are enough. A WebAssembly part (steps, gates, tools, tables, timers) is a
  Rust component for `wasm32-wasip2` (`wit-bindgen`), only if the
  toolchain is there: build it with `cargo build --release --target
  wasm32-wasip2` and copy the component to `plugin.wasm` in the plugin's
  folder.
- **The person sees your work at once**: their Stithy shows the working
  copy wherever its views are, marked as the development version, and
  reloads it whenever a file changes. A new `plugin.wasm` runs for them
  as soon as it is there. Nobody else sees it before it is released.
- **Git is Stithy's**: it commits what you changed after each of your
  turns, as the person, and pushes it. It merges teammates' work in.
  Don't commit or push yourself. Releasing a version is the person's
  (Release… on the plugin's page): keep `version` in the manifest as it is.
- **The SDK's types**: the tool `plugin_guide` with `file` gives
  `stithy.d.ts` (the bridge: `stithy.api`, events, `keep`, `dialog`),
  `api.d.ts` (Stithy's API: the paths and their types), `components.js`
  and `plugin.wit` (the WebAssembly worlds). Read `stithy.d.ts` before
  writing a view, and look up the API paths you use in `api.d.ts`.
- **Ask only for what it uses** (`[permissions]`: `api` scopes such as
  `tasks.read`). A person allows each, and less is easier to allow.
- **Use the page's theme**: the SDK's stylesheet is added to every view
  (Stithy's colours as CSS variables, light and dark), and a view works
  on a phone as well as on a desk.

";

static GUIDE: LazyLock<String> = LazyLock::new(|| {
    let writing = one_level_down(WRITING);
    let views = DOCS
        .find("\n## Using a plugin's views")
        .and_then(|at| DOCS[at + 1..].find("\n## ").map(|end| &DOCS[at + 1..at + 1 + end]))
        .unwrap_or_default();
    format!("{PREFACE}{views}\n{writing}")
});

/// A page as a part of the guide: each heading one level further down, so
/// its title sits beside "Using a plugin's views". Code blocks stay as they
/// are, since their `#` lines are comments.
fn one_level_down(page: &str) -> String {
    let mut code = false;
    let mut out = String::with_capacity(page.len() + 64);
    for line in page.lines() {
        if line.starts_with("```") {
            code = !code;
        }
        if !code && line.starts_with('#') {
            out.push('#');
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The guide, as Markdown.
pub fn text() -> &'static str {
    &GUIDE
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_guide_holds_the_docs_on_views_and_writing_a_plugin() {
        let guide = super::text();
        assert!(guide.starts_with("# Building a Stithy plugin"));
        assert!(guide.contains("## Using a plugin's views"));
        assert!(guide.contains("\n## Writing a plugin\n"));
        assert!(guide.contains("\n### The package\n"));
        assert!(!guide.contains("\n# Writing a plugin"));
        assert!(guide.contains("stithy-plugin.toml"));
        assert!(super::WIT.contains("world"));
    }

    /// The template's `AGENTS.md` is the guide: `STITHY_WRITE_BINDINGS=1`
    /// (as `gen-api-types` sets) writes it again when the guide changed.
    #[test]
    fn the_plugin_templates_agents_md_is_the_guide() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin-template/AGENTS.md");
        if std::env::var_os("STITHY_WRITE_BINDINGS").is_some() {
            std::fs::write(&path, super::text()).unwrap();
        }
        let written = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            written == super::text(),
            "plugin-template/AGENTS.md isn't the guide: run gen-api-types"
        );
    }
}
