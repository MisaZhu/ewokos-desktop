// os.app.Music — Window shell hosting `os.widget.MusicPlayer`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { MusicPlayerWidget } from "../widgets/player/MusicPlayerWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 820, height: 520 }}>
    <MusicPlayerWidget />
  </Window>
));
