/** Guest-physical addresses the host and VioletOS share (docs/specs/phone-controller.md
 *  0.1, docs/specs/host-services.md). Add what a service needs here, not in the service. */
export const RAM_BASE = 0x4000_0000;

export const FRAME = 0x7945_0000;
export const FRAME_RECORD = 0x798b_5000;

export const POWER = 0x4900_2000;
export const TOUCH_MODE = 0x4900_003c;
export const FRAME_BELL = 0x4900_5000;
export const CLOCK = 0x4910_0f00;

export const TOUCH_HEADER = 0x4912_0000;
export const TOUCH_RING = 0x4912_1000;
export const TOUCH_ACK = 0x4912_2000;
export const COMMAND_HEADER = 0x4912_4000;
export const GUEST_HEADER = 0x4912_8000;
export const EVENT_RING = 0x4912_9000;
export const LOG_RING = 0x4913_0000;
export const LARGE_ANSWER = 0x4913_8000;
export const COMMAND_RING = 0x4914_0000;
export const BULK_RING = 0x4915_0000;

export const AUDIO_CONTROL = 0x491a_0000;
export const AUDIO_GUEST = 0x491a_4000;
export const AUDIO_RING = 0x491b_0000;
export const VOLUME = 0x4920_4000;
export const MIC_WANTED = 0x4920_4030;
export const MIC_WRITTEN = 0x4920_4034;
export const MIC_RING = 0x4920_d000;

export const BOOT_LOG = 0x4922_0000;
export const NET = 0x4923_0000;
export const BOOT_REPORT = 0x4930_0000;

/** Magics and offsets of the phone's own protocols (docs/specs/phone-controller.md 1-8). */
export const VSHM = 0x4d48_5356;
export const VSHM_VERSION = 1;
/** At TOUCH_MODE: touches come through the VSHM ring, a serial byte only says "look". */
export const DBL1 = 0x4442_4c31;
export const DIRT = 0x5452_4944;
export const OLOG = 0x474f_4c4f;
export const RSM1 = 0x314d_5352;
export const AUD1 = 0x3144_5541;

/** Both VSHM headers and Display's acknowledge page start with magic, version, session. */
export const SESSION = 0x08;
export const TOUCH_HEAD = TOUCH_HEADER + 0x10;
export const COMMAND_HEAD = COMMAND_HEADER + 0x10;
export const COMMAND_TAIL = GUEST_HEADER + 0x18;
export const EVENT_HEAD = GUEST_HEADER + 0x1c;
export const LOG_HEAD = GUEST_HEADER + 0x28;
export const LARGE_ANSWER_SEQ = GUEST_HEADER + 0x34;
export const TELEMETRY = GUEST_HEADER + 0x80;

export const WIFI = 0x4900_1000;
export const WIFI_NETWORKS = 0x4900_1100;
export const WIFI_KEYS = 0x4900_1200;
