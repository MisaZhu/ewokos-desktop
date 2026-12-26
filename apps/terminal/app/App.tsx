// os.app.Terminal — Window shell hosting `os.widget.Terminal`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { TerminalWidget } from "../widgets/terminal/TerminalWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 860, height: 540 }}>
    <TerminalWidget />
  </Window>
));
