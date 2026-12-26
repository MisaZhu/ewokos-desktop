// os.service.Prism — Headless Desk Protocol v1.2 compositor lab RPC service.

import { host } from "nsh";
import { defineService } from "../../shared/entity";

export const prismService = defineService("os.service.Prism", {
  actions: {
    queryGpuCaps: () => host.call("ewok.gpu.info", {}),
    listWindows: () => host.call("ewok.wm.list", {}),
    selfId: () => host.call("ewok.window.selfId", {}),
    setBackdrop: (params: Record<string, unknown>) => host.call("ewok.window.setBackdrop", params),
    setTransform: (params: Record<string, unknown>) => host.call("ewok.window.setTransform", params),
    setRegions: (params: Record<string, unknown>) => host.call("ewok.window.setRegions", params),
    setCursor: (cursor: string) => host.call("ewok.window.setCursor", { cursor }),
    setCapturePreview: (params: Record<string, unknown>) =>
      host.call("ewok.window.setCapturePreview", params),
  },
});
