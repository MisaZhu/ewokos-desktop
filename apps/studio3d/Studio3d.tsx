// os.app.Studio3d — Window shell hosting `os.widget.Studio3dViewport`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { Studio3dViewportWidget } from "./studio3d-viewport-widget/Studio3dViewportWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 820, height: 520 }}>
    <Studio3dViewportWidget />
  </Window>
));
