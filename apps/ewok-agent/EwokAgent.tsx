// os.app.EwokAgent — Window shell hosting `os.widget.EwokAgent`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { EwokAgentWidget } from "./ewok-agent-widget/EwokAgentWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 720, height: 680 }}>
    <EwokAgentWidget />
  </Window>
));
