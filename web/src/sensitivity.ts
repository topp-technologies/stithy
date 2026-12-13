import type { Label } from "./api";

/** The sensitivity labels, from open to closed, and who may read each (a file's, a knowledge entry's). */
export const labels: { label: Label; name: string; hint: string }[] = [
  { label: "public", name: "Public", hint: "Could be published" },
  { label: "internal", name: "Internal", hint: "Every model, also in the cloud" },
  { label: "confidential", name: "Confidential", hint: "Only models on your own servers or this machine" },
  { label: "restricted", name: "Restricted", hint: "Only models on the machine Stithy runs on" },
];
