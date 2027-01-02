export class Safari {}
export async function findSafari({ platform = process.platform } = {}) {
  if (platform !== "darwin") return { missing: "Safari exists on macOS only" };
  return { missing: "not written yet" };
}
