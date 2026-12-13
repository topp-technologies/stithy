import type { AddressInfo } from "node:net";

/** The port a test's own server listens on. */
export function serverPort(server: { address(): AddressInfo | string | null }): number {
  const address = server.address();

  if (address === null || !(address instanceof Object)) throw new Error("the server isn't listening on a port");

  return address.port;
}
