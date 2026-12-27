// os.app.Finder — Window shell hosting `os.widget.FinderBrowser`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { FinderBrowserWidget } from "./finder-browser-widget/FinderBrowserWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 920, height: 580 }}>
    <FinderBrowserWidget />
  </Window>
));
