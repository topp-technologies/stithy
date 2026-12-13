// Whose turn, the board's home, as its plugin's view: built by
// vite.views.config.ts with STITHY_VIEWS_OF=whose-turn.

import { WhoseTurn } from "../../pages/WhoseTurn";
import { startBoardView } from "../board";

void startBoardView((props) => <WhoseTurn {...props} />);
