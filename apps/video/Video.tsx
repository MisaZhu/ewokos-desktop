// os.app.Video — Window shell hosting `os.widget.VideoPlayer`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { VideoPlayerWidget } from "./video-player-widget/VideoPlayerWidget";

mount(() => (
  <Window id="main" transparent defaultSize={{ width: 840, height: 520 }}>
    <VideoPlayerWidget />
  </Window>
));
