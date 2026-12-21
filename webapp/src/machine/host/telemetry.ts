import type {GuestRam} from './guest-ram';
import {TELEMETRY} from './layout';

/** What the Open Runtime says about itself, at least every 50 ms (docs/specs/phone-controller.md 4.4). */
export interface Telemetry {
  locked: boolean;
  /** Unlocked at least once since the boot. */
  opened: boolean;
  /** A prompt of the system covers the app. */
  covered: boolean;
  asleep: boolean;
  homeRuns: boolean;
  frontPid: number;
  running: number;
  /** Frames the runtime has shown. */
  presents: number;
  /** 'home', 'chess', ... or '' when only the plain list of apps is there. */
  frontApp: string;
}

/** Null before the first report, or while one is being written. */
export function readTelemetry(ram: GuestRam): Telemetry | null {
  const seq = ram.load32(TELEMETRY);
  if (!seq || seq & 1) return null;
  const flags = ram.load32(TELEMETRY + 0x04);
  const name = ram.read(TELEMETRY + 0x20, 32);
  const end = name.indexOf(0);
  const frontApp = new TextDecoder().decode(end < 0 ? name : name.subarray(0, end));
  const report: Telemetry = {
    locked: !!(flags & 1),
    opened: !!(flags & 2),
    covered: !!(flags & 8),
    asleep: !!(flags & 16),
    homeRuns: !!(flags & 256),
    frontPid: ram.load32(TELEMETRY + 0x08),
    running: ram.load32(TELEMETRY + 0x0c),
    presents: ram.load32(TELEMETRY + 0x14),
    frontApp: frontApp === 'apps' ? '' : frontApp,
  };
  return ram.load32(TELEMETRY) === seq ? report : null;
}
