# Task map

An example plugin of views: the project's tasks as a tree of tasks and
sub-tasks on the board, beside Whose turn and Table. Each task is coloured
by where it is in its workflow and outlined where an agent works on it.
It follows the board's filters and opens a task on its page.

It is plain HTML, CSS and JavaScript written with Stithy's view SDK
([Writing a plugin](../../../docs/writing-plugins.md#views)), with no build step and no
WebAssembly. It asks to read tasks and see agents.

To install it, pack it and add the package in the marketplace (**Choose a
.stithy file**):

```sh
tar czf task-map.stithy stithy-plugin.toml view
```

`web/e2e/example-task-map.spec.ts` installs it the same way.

To develop plugins of your own with an agent, start a plugin collection in
Stithy (Marketplace → Development), or a repository from
`plugin-template/`, whose `AGENTS.md` is the guide agents follow.

## License

MIT No Attribution (`SPDX-License-Identifier: MIT-0`): copy it into a plugin
under any license, without keeping a notice.
