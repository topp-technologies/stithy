# Pulse

An example plugin of views: the board as charts, beside Whose turn and
Table.

| Chart | What it shows |
| --- | --- |
| Key figures | Open tasks, agents asking, tasks with an agent at work, tasks waiting over two days, tasks done this week |
| Flow | One bar per column of a workflow, as high as its tasks, joined by ribbons: where work piles up |
| Agents | The project's agents by what they do: working, asking, idle, starting |
| Time in column | Each open task as a dot, by how long it has been in its column. Ringed when it waited over two days with no agent at work. A click opens it |
| Last 14 days | Tasks made and done per day |

It follows the board's filters: the charts show the tasks they let through,
and Flow the workflow picked there (else the one with the most tasks).

It is plain HTML, CSS and JavaScript with SVG, written with Stithy's view
SDK ([Writing a plugin](../../../docs/writing-plugins.md#views)), with no
build step, no chart library and no WebAssembly. It asks to read tasks and
see agents.

To install it, pack it and add the package in the marketplace (**Choose a
.stithy file**):

```sh
tar czf pulse.stithy stithy-plugin.toml view
```

`web/e2e/example-pulse.spec.ts` installs it the same way.

## License

MIT No Attribution (`SPDX-License-Identifier: MIT-0`): copy it into a plugin
under any license, without keeping a notice.
