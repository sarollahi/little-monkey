import { invoke } from "@tauri-apps/api/core";

export interface SimulatorDevice {
  udid: string;
  name: string;
  /** Such as "iOS 26.2". */
  system: string;
  running: boolean;
}

export interface SimulatorView {
  devices: SimulatorDevice[];
  /** Whether AXe is installed: without it there is only the picture. */
  can_touch: boolean;
  install_axe: string;
}

/** Places are parts of the picture's width and height, from 0 to 1. */
export type SimulatorTouch =
  | { kind: "tap"; x: number; y: number }
  | { kind: "swipe"; from: [number, number]; to: [number, number] }
  | { kind: "type"; text: string; submit: boolean }
  | { kind: "home" };

export const iosSimulator = {
  available: () => invoke<boolean>("ios_simulator_available"),
  view: () => invoke<SimulatorView>("ios_simulator_view"),
  run: (udid: string, on: boolean) => invoke<void>("ios_simulator_run", { udid, on }),
  install: (udid: string, path: string) => invoke<void>("ios_simulator_install", { udid, path }),
  picture: async (udid: string) =>
    new Blob([await invoke<ArrayBuffer>("ios_simulator_picture", { udid })], { type: "image/jpeg" }),
  touch: (udid: string, touch: SimulatorTouch, landscape: boolean) =>
    invoke<void>("ios_simulator_touch", { udid, touch, landscape }),
};

/** A press that moves further than this part of the picture is a swipe. */
const SWIPE_FROM = 0.03;

export function touchBetween(from: [number, number], to: [number, number]): SimulatorTouch {
  const moved = Math.hypot(to[0] - from[0], to[1] - from[1]);
  return moved < SWIPE_FROM ? { kind: "tap", x: from[0], y: from[1] } : { kind: "swipe", from, to };
}

/** The device that runs, or else the first one of the newest system. */
export function deviceToShow(devices: SimulatorDevice[], chosen: string | null): SimulatorDevice | null {
  const newest = devices[devices.length - 1]?.system;
  return devices.find((device) => device.udid === chosen)
    ?? devices.find((device) => device.running)
    ?? devices.find((device) => device.system === newest)
    ?? null;
}
