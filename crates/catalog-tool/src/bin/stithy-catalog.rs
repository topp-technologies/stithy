//! `stithy-catalog`: builds the catalog of the plugins that come with Stithy
//! (its default set) into a folder, `target/catalog` unless told otherwise:
//! the local copy a build ships beside the binary, and what a development
//! build finds by itself.

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser)]
#[command(about = "Builds the catalog of Stithy's own plugins")]
struct Args {
    /// Where to write index.json and the packages.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Folders of built views (dist/plugin-views); by default web/dist's.
    #[arg(long)]
    views: Vec<PathBuf>,
    /// Signs the index with this key (`stithyd plugin key`), for serving it
    /// at an address; STITHY_CATALOG_KEY names one too.
    #[arg(long, env = "STITHY_CATALOG_KEY")]
    sign: Option<PathBuf>,
    /// The folder of workflows and blocks (catalog/library by default).
    #[arg(long)]
    library: Option<PathBuf>,
    /// The folder of items of plugins' categories (catalog/items by default).
    #[arg(long)]
    items: Option<PathBuf>,
    /// Start a new index, leaving out what the folder had.
    #[arg(long)]
    fresh: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = args.out.unwrap_or_else(|| stithy_catalog_tool::default_out(&workspace));
    let views = if args.views.is_empty() {
        vec![workspace.join("web/dist/plugin-views")]
    } else {
        args.views
    };
    if args.fresh {
        let _ = std::fs::remove_dir_all(&out);
    }
    let plugins: Vec<_> = stithy_plugin_dist::PLUGINS
        .iter()
        .filter(|p| !p.manifest.is_empty())
        .map(|p| stithy_catalog_tool::Plugin {
            manifest: p.manifest,
            wasm: p.wasm,
        })
        .collect();
    let index = stithy_catalog_tool::build(
        &plugins,
        &stithy_catalog_tool::Options {
            out: out.clone(),
            views,
            library: vec![
                args.library
                    .clone()
                    .unwrap_or_else(|| workspace.join("catalog/library")),
            ],
            items: vec![args.items.clone().unwrap_or_else(|| workspace.join("catalog/items"))],
            sign: args.sign.clone(),
            id: "stithy".into(),
            name: "Stithy".into(),
            default: true,
        },
    )?;
    println!("{}: {} entries", out.display(), index.entries.len());
    Ok(())
}
