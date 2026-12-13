// The board's table, as its plugin's view: built by vite.views.config.ts
// with STITHY_VIEWS_OF=table.

import { BoardTable } from "../../pages/BoardTable";
import { startBoardView } from "../board";

void startBoardView((props) => <BoardTable {...props} />);
