// os.app.Matrix3d — Window shell hosting `os.widget.Matrix3dViewport`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { Matrix3dViewportWidget } from "./matrix3d-viewport-widget/Matrix3dViewportWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 960, height: 600 }}>
    <Matrix3dViewportWidget />
  </Window>
));
