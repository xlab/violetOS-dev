import type {MachineState, PaneTransport} from '../machine/types';

/** 'idle' waits for the phone, 'connecting' for the first bytes, 'ended' for the user. */
export type PaneStatus = 'idle' | 'connecting' | 'live' | 'ended';

export interface Grid {
  cols: number;
  rows: number;
}

export interface SessionState {
  status: PaneStatus;
  /** How the shell ended. */
  code: number | null;
  /** Why there is no shell yet, when the transport said so. */
  problem: string;
}

export interface SessionHost {
  /** Settles when the terminal has read the data. */
  write(data: string | Uint8Array): Promise<void>;
  onState(state: SessionState): void;
}

/**
 * Undoes what the last shell or program may have left on: other screen, margins,
 * mouse, key and paste modes. The saves are there because leaving the other screen
 * and setting margins both move the cursor.
 */
const RESET_MODES =
  '\x1b7\x1b[?1049l\x1b7\x1b[r\x1b8\x1b[?7h' +
  '\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b[=0u\x1b[?25h\x1b[0m';
/** To the end of the line and erase it: a half-typed line must not become part of a command. */
const CLEAR_LINE = '\x05\x15';
const RETRY_MS = [500, 1000, 2000, 4000, 8000];

/** Keeps one pane connected to a shell while the phone comes and goes. */
export class PaneSession {
  private status: PaneStatus = 'idle';
  private problem = '';
  private phone: Pick<MachineState, 'phase' | 'shell'> = {phase: 'off', shell: 'waiting'};
  private grid: Grid | null = null;
  private sentGrid: Grid | null = null;
  /** Callbacks of an earlier connection carry an older number and are dropped. */
  private connection = 0;
  private used = false;
  private commands: string[] = [];
  private failures = 0;
  private retry: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly transport: PaneTransport,
    private readonly host: SessionHost,
  ) {}

  /** Call with every change of the machine's state. */
  follow(phone: Pick<MachineState, 'phase' | 'shell'>): void {
    const back = phone.shell === 'connected' && this.phone.shell !== 'connected';
    this.phone = phone;
    if (phone.phase === 'off' || phone.phase === 'starting' || phone.phase === 'failed') {
      this.drop();
      this.failures = 0;
      return;
    }
    if (back) this.stopRetry();
    this.connect();
  }

  /** The terminal's size. The first one also says that the terminal can draw. */
  resize(grid: Grid): void {
    this.grid = grid;
    if (this.status === 'live') this.sendGrid();
    else this.connect();
  }

  input(text: string): void {
    if (this.status === 'live') this.transport.sendInput(text);
    else if (this.status === 'ended' && text === '\r') this.renew();
    else if (text === '\f') void this.host.write('\x1b[H\x1b[2J'); // the shell clears its screen itself
  }

  /** Types a command line, as soon as a shell is there. */
  run(command: string): void {
    this.commands.push(command);
    if (this.status === 'live') this.typeCommands();
    else this.renew();
  }

  /** A new shell in place of the one that ended. */
  renew(): void {
    if (this.status !== 'ended') return;
    this.setState('idle');
    this.connect();
  }

  close(): void {
    this.drop();
    this.commands = [];
  }

  private connect(): void {
    if (this.status !== 'idle' || this.retry !== undefined || !this.grid) return;
    if (this.phone.phase !== 'running' || this.phone.shell === 'missing') return;
    const connection = ++this.connection;
    const current = () => connection === this.connection;
    if (this.used) void this.host.write(`${RESET_MODES}\r\n`);
    this.setState('connecting', this.problem);
    this.sentGrid = this.grid;
    this.transport.connect(
      {
        onData: bytes => {
          if (!current()) return;
          if (this.status === 'connecting') this.connected();
          // The transport waits for this, so that the phone cannot outrun the terminal.
          return this.host.write(bytes);
        },
        onExit: ({code, message}) => {
          if (!current()) return;
          this.connection++;
          if (code === null) this.lost(message);
          else this.setState('ended', '', code);
        },
        onError: message => {
          if (current() && this.status === 'connecting') this.setState('connecting', message);
        },
      },
      this.grid,
    );
  }

  private connected(): void {
    this.used = true;
    this.failures = 0;
    this.setState('live');
    this.sendGrid();
    // After the bytes that said so, which hold the greeting or the prompt.
    const connection = this.connection;
    queueMicrotask(() => {
      if (connection === this.connection) this.typeCommands();
    });
  }

  /** The connection broke, not the shell: try again, less often each time. */
  private lost(message: string): void {
    this.setState('idle', message);
    const wait = RETRY_MS[Math.min(this.failures++, RETRY_MS.length - 1)];
    this.retry = setTimeout(() => {
      this.retry = undefined;
      this.connect();
    }, wait);
  }

  private drop(): void {
    this.stopRetry();
    if (this.status === 'idle' && !this.problem) return;
    const open = this.status === 'connecting' || this.status === 'live';
    this.connection++;
    this.setState('idle');
    if (open) this.transport.disconnect();
  }

  private stopRetry(): void {
    clearTimeout(this.retry);
    this.retry = undefined;
  }

  private sendGrid(): void {
    const {grid, sentGrid} = this;
    if (!grid || (grid.cols === sentGrid?.cols && grid.rows === sentGrid.rows)) return;
    this.sentGrid = grid;
    this.transport.resize(grid.cols, grid.rows);
  }

  private typeCommands(): void {
    for (const command of this.commands.splice(0))
      this.transport.sendInput(`${CLEAR_LINE}${command.trimEnd().replace(/\r?\n/g, '\r')}\r`);
  }

  private setState(status: PaneStatus, problem = '', code: number | null = null): void {
    this.status = status;
    this.problem = problem;
    this.host.onState({status, code, problem});
  }
}
