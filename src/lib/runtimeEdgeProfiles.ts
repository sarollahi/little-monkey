import type {
  BenchmarkHistoryEntry,
  HardwareProfile,
  HardwareSnapshot,
  M3HardwareCompatibilityReport,
} from "./runtimeHubClient";
import { translate } from "./i18n";
import "./i18n/settingsTexts";

export type EdgeProfileKind =
  | "jetson"
  | "raspberry_pi"
  | "apple_silicon"
  | "legacy_cuda"
  | "amd_apu"
  | "low_memory_homelab"
  | "mini_pc"
  | "general";

export interface EdgeRuntimeProfile {
  kind: EdgeProfileKind;
  label: string;
  confidence: "confirmed" | "inferred";
  summary: string;
  recommendedRuntime: "llama_cpp" | "ollama" | "mlx";
  recommendedModelClass: string;
  expectedSpeed: string;
  contextTokens: number;
  processSlots: number;
  requiredComponents: string[];
  fallbacks: string[];
  evidence: string[];
}

const GIB = 1024 ** 3;

function containsAny(value: string, needles: string[]): boolean {
  const lower = value.toLowerCase();
  return needles.some((needle) => lower.includes(needle));
}

function acceleratorNames(snapshot: HardwareSnapshot): string[] {
  return snapshot.platform.accelerators.flatMap((accelerator) => accelerator.device_names);
}

function baseProfile(
  snapshot: HardwareSnapshot,
  profile: HardwareProfile,
  compatibility: M3HardwareCompatibilityReport | null,
): EdgeRuntimeProfile {
  const memoryGiB = snapshot.total_ram_bytes / GIB;
  const names = acceleratorNames(snapshot);
  const evidence = [
    `${snapshot.platform.os}/${snapshot.platform.arch}`,
    `${memoryGiB.toFixed(1)} GiB RAM`,
    translate("RuntimeEdgeProfiles.logicalCpus", { logicalCpuCount: snapshot.logical_cpu_count }),
  ];
  if (names.length) evidence.push(translate("RuntimeEdgeProfiles.detectedAccelerator", { names: names.join(", ") }));

  if (compatibility?.jetson.detected) {
    const model = compatibility.jetson.model ?? "NVIDIA Jetson";
    return {
      kind: "jetson",
      label: "NVIDIA Jetson",
      confidence: "confirmed",
      summary: translate("RuntimeEdgeProfiles.needsJetsonL4tCompatibleCuda", { model }),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: memoryGiB >= 16 ? "7B–13B Q4, subject to measured fit" : "1B–7B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.hardwareDependentRunLocalBenchmark"),
      contextTokens: memoryGiB >= 16 ? 8192 : 4096,
      processSlots: 1,
      requiredComponents: [translate("RuntimeEdgeProfiles.jetsonL4tCompatibleCudaBuild"), "matching NVIDIA driver/runtime", "verified GGUF model"],
      fallbacks: [translate("RuntimeEdgeProfiles.cpuOnlyLlamaCppSmaller"), translate("RuntimeEdgeProfiles.reduceContextBeforeReducingSafety")],
      evidence: [...evidence, model],
    };
  }

  const allNames = names.join(" ");
  const raspberryEvidence = containsAny(allNames, ["videocore", "raspberry", "broadcom"]);
  if (snapshot.platform.os === "linux" && snapshot.platform.arch === "aarch64" && (raspberryEvidence || memoryGiB <= 16)) {
    return {
      kind: "raspberry_pi",
      label: raspberryEvidence ? translate("RuntimeEdgeProfiles.raspberryPi") : translate("RuntimeEdgeProfiles.armSbcRaspberryPiClass"),
      confidence: raspberryEvidence ? "confirmed" : "inferred",
      summary: raspberryEvidence
        ? translate("RuntimeEdgeProfiles.raspberryPiClassArmDevice")
        : translate("RuntimeEdgeProfiles.looksLikeLowPowerLinux"),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: memoryGiB >= 8 ? "1B–3B Q4" : "sub-2B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.interactiveOnlySmallModelsLarge"),
      contextTokens: memoryGiB >= 8 ? 4096 : 2048,
      processSlots: 1,
      requiredComponents: [translate("RuntimeEdgeProfiles.arm64LlamaCppBuild"), "verified GGUF model", "active cooling for sustained inference"],
      fallbacks: [translate("RuntimeEdgeProfiles.usePairedHomelabRunner"), translate("RuntimeEdgeProfiles.chooseSmallerQuantizationContext")],
      evidence,
    };
  }

  const hasMetal = snapshot.platform.accelerators.some((entry) => entry.kind === "metal" && entry.available);
  if (snapshot.platform.os === "macos" && snapshot.platform.arch === "aarch64" && hasMetal) {
    return {
      kind: "apple_silicon",
      label: "Apple Silicon",
      confidence: "confirmed",
      summary: translate("RuntimeEdgeProfiles.unifiedMemoryCanServeCpu"),
      recommendedRuntime: snapshot.platform.supported_runtimes.includes("llama_cpp") ? "llama_cpp" : "mlx",
      recommendedModelClass: memoryGiB >= 32 ? "7B–30B Q4, subject to measured fit" : memoryGiB >= 16 ? "3B–13B Q4" : "1B–7B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.useBuiltBenchmarkUnifiedMemory"),
      contextTokens: memoryGiB >= 32 ? 16384 : memoryGiB >= 16 ? 8192 : 4096,
      processSlots: Math.max(1, Math.min(2, profile.recommended_process_slots)),
      requiredComponents: [translate("RuntimeEdgeProfiles.metalEnabledLlamaCppVerified"), "verified model package"],
      fallbacks: [translate("RuntimeEdgeProfiles.reduceContextKvCache"), translate("RuntimeEdgeProfiles.useSmallerQuantization"), translate("RuntimeEdgeProfiles.unloadCompetingResidentModels")],
      evidence,
    };
  }

  const cuda = compatibility?.accelerators.find((entry) => entry.kind === "cuda");
  if (cuda?.status === "driver_too_old") {
    return {
      kind: "legacy_cuda",
      label: translate("RuntimeEdgeProfiles.legacyCudaGpu"),
      confidence: "confirmed",
      summary: translate("RuntimeEdgeProfiles.nvidiaDeviceWasFoundBut"),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: translate("RuntimeEdgeProfiles.cpuFitQ4ModelUntil"),
      expectedSpeed: translate("RuntimeEdgeProfiles.gpuAccelerationBlockedCpuThroughput"),
      contextTokens: memoryGiB >= 16 ? 4096 : 2048,
      processSlots: 1,
      requiredComponents: [translate("RuntimeEdgeProfiles.supportedNvidiaDriver"), "matching CUDA-enabled llama.cpp build"],
      fallbacks: [translate("RuntimeEdgeProfiles.cpuOnlyLlamaCpp"), translate("RuntimeEdgeProfiles.upgradeDriverRuntimeBeforeSelecting")],
      evidence: [...evidence, cuda.summary],
    };
  }

  const hasAmdApu = containsAny(allNames, ["radeon graphics", "apu", "vega"]);
  if (hasAmdApu) {
    return {
      kind: "amd_apu",
      label: "AMD APU",
      confidence: "inferred",
      summary: translate("RuntimeEdgeProfiles.integratedAmdGraphicsDeviceWas"),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: memoryGiB >= 16 ? "3B–7B Q4" : "1B–3B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.treatVulkanRocmAccelerationProvisional"),
      contextTokens: memoryGiB >= 16 ? 4096 : 2048,
      processSlots: 1,
      requiredComponents: [translate("RuntimeEdgeProfiles.confirmedVulkanRocmDriver"), "matching llama.cpp backend", "verified GGUF model"],
      fallbacks: [translate("RuntimeEdgeProfiles.cpuOnlyLlamaCpp"), translate("RuntimeEdgeProfiles.useSmallerModelContext")],
      evidence,
    };
  }

  if (memoryGiB < 8) {
    return {
      kind: "low_memory_homelab",
      label: translate("RuntimeEdgeProfiles.lowMemoryHomelab"),
      confidence: "confirmed",
      summary: translate("RuntimeEdgeProfiles.availableMemoryPrimaryConstraintKeep"),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: "sub-3B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.suitableLightweightChatRoutingEmbeddings"),
      contextTokens: 2048,
      processSlots: 1,
      requiredComponents: [translate("RuntimeEdgeProfiles.cpuLlamaCppBuild"), "verified compact GGUF model"],
      fallbacks: [translate("RuntimeEdgeProfiles.usePairedLargerNode"), translate("RuntimeEdgeProfiles.queueRatherThanParallelizeRuns")],
      evidence,
    };
  }

  const noDiscreteGpu = !snapshot.platform.accelerators.some((entry) =>
    entry.available && ["cuda", "rocm", "metal"].includes(entry.kind),
  );
  if (noDiscreteGpu && snapshot.logical_cpu_count <= 16 && memoryGiB <= 32) {
    return {
      kind: "mini_pc",
      label: translate("RuntimeEdgeProfiles.cpuMiniPcProfile"),
      confidence: "inferred",
      summary: translate("RuntimeEdgeProfiles.machineLooksLikeCompactCpu"),
      recommendedRuntime: "llama_cpp",
      recommendedModelClass: memoryGiB >= 16 ? "3B–7B Q4" : "1B–3B Q4",
      expectedSpeed: translate("RuntimeEdgeProfiles.goodBackgroundLightweightInteractiveWork"),
      contextTokens: memoryGiB >= 16 ? 8192 : 4096,
      processSlots: Math.max(1, Math.min(2, profile.recommended_process_slots)),
      requiredComponents: [translate("RuntimeEdgeProfiles.cpuOptimizedLlamaCppBuild"), "verified GGUF model"],
      fallbacks: [translate("RuntimeEdgeProfiles.queueConcurrentWork"), translate("RuntimeEdgeProfiles.useRemoteAcceleratorLargerModels")],
      evidence,
    };
  }

  return {
    kind: "general",
    label: translate("RuntimeEdgeProfiles.generalPurposeRuntime"),
    confidence: "inferred",
    summary: translate("RuntimeEdgeProfiles.noNarrowerEdgeDeviceSignature"),
    recommendedRuntime: profile.preferred_accelerator === "metal" ? "mlx" : "llama_cpp",
    recommendedModelClass: translate("RuntimeEdgeProfiles.chooseLiveHardwareFitReport"),
    expectedSpeed: translate("RuntimeEdgeProfiles.runLocalBenchmarkTaskSpecific"),
    contextTokens: profile.tier === "performance" ? 16384 : profile.tier === "balanced" ? 8192 : 4096,
    processSlots: profile.recommended_process_slots,
    requiredComponents: [translate("RuntimeEdgeProfiles.verifiedRuntimeComponent"), "verified model package"],
    fallbacks: [translate("RuntimeEdgeProfiles.useRuntimeHubOffloadPlanner"), translate("RuntimeEdgeProfiles.reduceContextModelSizeWhen")],
    evidence,
  };
}

/**
 * Produces a conservative, explainable local device profile. It never claims
 * a backend is usable merely from a product name: confirmed compatibility and
 * the existing runtime/load gates remain authoritative.
 */
export function resolveEdgeRuntimeProfile(
  snapshot: HardwareSnapshot,
  profile: HardwareProfile,
  compatibility: M3HardwareCompatibilityReport | null,
  benchmarks: BenchmarkHistoryEntry[] = [],
): EdgeRuntimeProfile {
  return withMeasuredSpeed(baseProfile(snapshot, profile, compatibility), benchmarks);
}

/**
 * Replaces the "run the local benchmark" deferral with the number, once there is
 * one.
 *
 * Every `expectedSpeed` string here is a hedge written for a machine that had
 * never been measured — seven of the eight profiles defer to a benchmark that,
 * until now, was measured and then discarded. When a real measurement exists for
 * this machine the hedge is no longer the honest answer, and the measurement is.
 *
 * Three rules keep it honest:
 *
 * - only entries whose `freshness` is `thisMachine` count, so a report carried
 *   over from other hardware can never be shown as this machine's;
 * - only entries with runtime-side evidence and at least two complete measured
 *   samples qualify; legacy runs remain visible in history but not as a
 *   verified machine-speed headline;
 * - only entries that actually produced a decode rate count — a run whose rate
 *   was unavailable has nothing to say here;
 * - the prose is *appended*, not replaced. The profile's own caveat about
 *   context length and concurrency is still true; the measurement adds evidence
 *   rather than overriding advice it does not cover.
 */
function withMeasuredSpeed(
  profile: EdgeRuntimeProfile,
  benchmarks: BenchmarkHistoryEntry[],
): EdgeRuntimeProfile {
  const measured = benchmarks.filter(
    (entry) =>
      entry.freshness.state === "thisMachine" &&
      entry.evidence !== null &&
      entry.evidence.completedMeasuredRepeats >= 2 &&
      entry.report.decodeTokensPerSecond !== null &&
      entry.report.decodeTokensPerSecond.n >= 2,
  );
  if (!measured.length) return profile;

  // The fastest measured pair, because the question this line answers is what
  // this machine is capable of, not what the most recently benchmarked model
  // happened to do.
  const best = measured.reduce((fastest, entry) =>
    // Non-null on both sides by the filter above.
    entry.report.decodeTokensPerSecond!.median > fastest.report.decodeTokensPerSecond!.median
      ? entry
      : fastest,
  );
  const rate = best.report.decodeTokensPerSecond!;
  return {
    ...profile,
    expectedSpeed: translate("RuntimeEdgeProfiles.measuredHereTokSDecode", { expectedSpeed: profile.expectedSpeed, median: rate.median.toLocaleString(undefined, {
      maximumFractionDigits: 1,
    }), model: best.report.model, runtimeId: best.report.runtimeId, n: rate.n }),
    evidence: [
      ...profile.evidence,
      translate(measured.length === 1 ? "RuntimeEdgeProfiles.benchmarkedMachineModel" : "RuntimeEdgeProfiles.benchmarkedMachineModels", { count: measured.length }),
    ],
  };
}
