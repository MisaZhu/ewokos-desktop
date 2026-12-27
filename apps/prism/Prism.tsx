// os.app.Prism — Window shell hosting `os.widget.PrismStudio`.

import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { PrismStudioWidget, triggerPrismEscapeExpose } from "./prism-studio-widget/PrismStudioWidget";

mount(() => (
  <Window
    id="main"
    title="Prism"
    transparent
    onKeyDown={(e: { key?: string; code?: string }) => {
      const k = e?.key ?? e?.code ?? "";
      if (k === "Escape") triggerPrismEscapeExpose();
    }}
    defaultPosition="center"
    defaultSize={{ width: 840, height: 530 }}
  >
    <PrismStudioWidget />
  </Window>
));
