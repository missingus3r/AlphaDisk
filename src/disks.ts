// The big disk figures of Buscar: total, used and free of each local disk and of all of them together.
import type { VolumeInfo, VolumeStatus } from "./model";

/** How much room is left, as a color: green from 25 % free, amber from 10 %, red below. */
export type FreeLevel = "ok" | "warn" | "low";

export function freeLevel(free: number, capacity: number): FreeLevel {
  if (capacity <= 0) return "low";
  const share = free / capacity;
  if (share >= 0.25) return "ok";
  if (share >= 0.1) return "warn";
  return "low";
}

/** Whole percent free, rounded down: 24,9 % shows «24 %», amber like its color (rounding up would say «25 %»). */
export function freePercent(free: number, capacity: number): number {
  if (capacity <= 0) return 0;
  return Math.floor((free / capacity) * 100 + 1e-9);
}

/** A column of the row: a disk, or all of them (`letter` null). `indexed`: it can be picked for the header. */
export interface DiskCard {
  letter: string | null;
  label: string;
  capacity: number;
  used: number;
  free: number;
  indexed: boolean;
}

/**
 * «Todos» and then every local disk (Drive adds no room of its own), in the order of the volume list. An indexed
 * disk takes its numbers from its status, which comes with every index event; a disk with no capacity (an empty
 * card reader) is left out, and a single disk gets no «Todos».
 */
export function diskCards(infos: VolumeInfo[], statuses: Record<string, VolumeStatus>): DiskCard[] {
  const disks: DiskCard[] = [];
  for (const v of infos) {
    if (v.cloud) continue;
    const s = statuses[v.letter];
    const capacity = s?.capacity || v.capacity;
    const free = Math.min(capacity, s ? s.free : v.free);
    if (capacity <= 0) continue;
    disks.push({ letter: v.letter, label: v.label, capacity, used: capacity - free, free, indexed: !!s });
  }
  if (disks.length < 2) return disks;
  const sum = (f: (d: DiskCard) => number) => disks.reduce((a, d) => a + f(d), 0);
  const all: DiskCard = { letter: null, label: "", capacity: sum((d) => d.capacity), used: sum((d) => d.used), free: sum((d) => d.free), indexed: false };
  return [all, ...disks];
}
