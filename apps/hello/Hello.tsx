// os.app.Hello — Window shell hosting `os.widget.HelloShowcase` (also embeddable via `<Application id="os.app.Hello" />`).

import { Window } from "nsh/desktop";
import { type EmbeddedComponentProps, mountIfRoot } from "../shared/embed";
import { HelloShowcaseWidget, type HelloShowcaseParams } from "./hello-showcase-widget/HelloShowcaseWidget";

export function HelloApp(props: EmbeddedComponentProps<HelloShowcaseParams> = {}) {
  return <HelloShowcaseWidget params={props.params} />;
}

export default HelloApp;

mountIfRoot("os.app.Hello", () => (
  <Window id="main" transparent defaultSize={{ width: 960, height: 600 }}>
    <HelloApp />
  </Window>
));
