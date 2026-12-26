
import { translate } from "./i18n";
import "./i18n/settingsTexts";/**
 * Human-readable hardware warnings for the first-run model step.
 * These are conservative capability diagnostics, NOT evidence a particular
 * model will fit available VRAM/RAM or follow tool-call instructions.
 */
export interface FirstRunHardwareProfile {
  os: string;
  arch: string;
  availableRamBytes: number;
  supportedRuntimes: readonly string[];
  metalAvailable: boolean;
}
export function firstRunHardwareWarnings(hardware: FirstRunHardwareProfile): string[] {
  const warnings: string[] = [];
  if (hardware.supportedRuntimes.length === 0) {
    warnings.push(translate("FirstRunHardwareGuidance.noSupportedLocalModelRuntime"));
  }
  if (hardware.os !== "macos" || hardware.arch !== "aarch64" || !hardware.metalAvailable) {
    warnings.push(translate("FirstRunHardwareGuidance.mlxRequiresAppleSiliconWorking"));
  }
  if (hardware.availableRamBytes < 4 * 1024 ** 3) {
    warnings.push(translate("FirstRunHardwareGuidance.lessThan4GibSystem"));
  }
  return warnings;
}
