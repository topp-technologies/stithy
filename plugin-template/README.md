# Stithy plugins

Plugins for [Stithy](https://github.com/topp-technologies/stithy), one folder each, with
`stithy-plugin.toml` at the folder's root.

They are developed and released from Stithy (Marketplace → Development):
each person works on a plugin on a branch of their own, in sessions with an
agent, and sees their working copy at once. `AGENTS.md` is the guide agents
follow here. A release tags `<plugin>/v<version>` on `main` and adds the
plugin's package to the branch `stithy-catalog`, which every Stithy that
connects this repository reads as a catalog.

To start a collection from this template outside Stithy, make a repository
from it, change `name` in `stithy-collection.toml`, and connect the
repository to a collection in Stithy (Marketplace → Development → New
collection, then **Connect a remote**). A plugin folder made by hand works
too: Stithy only needs its `stithy-plugin.toml`.

## License

The plugins here are under the license their authors choose. The files
this collection started from (Stithy's plugin template) are under MIT No
Attribution: change, keep or drop them freely, without keeping this text.

<details><summary>MIT No Attribution</summary>

```
Copyright 2026 Thomas Topp

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

</details>
