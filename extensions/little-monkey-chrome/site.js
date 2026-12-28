/** The site of an address, as Chrome's permissions name it, or null for what is no website. */
export function siteOf(address) {
  try {
    const { protocol, hostname } = new URL(address);
    return ["http:", "https:"].includes(protocol) ? { host: hostname, pattern: `${protocol}//${hostname}/*` } : null;
  } catch {
    return null;
  }
}
