import type {MachineState} from '../machine/types';
import type {PaneInfo} from './pane-set';

export interface PaneNote {
  text: string;
  action?: {label: string; does: 'start-phone' | 'new-shell'};
}

/** What stands between a pane and its shell, for people; null when nothing does. */
export function paneNote(
  {status, code, problem}: Pick<PaneInfo, 'status' | 'code' | 'problem'>,
  {phase, detail, shell}: Pick<MachineState, 'phase' | 'detail' | 'shell'>,
): PaneNote | null {
  switch (phase) {
    case 'off':
      return {text: 'The phone is off', action: {label: 'Start', does: 'start-phone'}};
    case 'failed':
      return {text: detail || 'The phone stopped', action: {label: 'Start again', does: 'start-phone'}};
    case 'starting':
    case 'booting':
      return {text: 'Waiting for the phone to start'};
  }
  if (status === 'ended') {
    return {text: code ? `Shell ended with code ${code}` : 'Shell ended', action: {label: 'New shell', does: 'new-shell'}};
  }
  if (shell === 'missing') return {text: 'This VioletOS has no shell program, so there is nothing to connect to'};
  if (status === 'live') return null;
  if (problem) return {text: `${problem.replace(/[.\s]*$/, '.')} Trying again`};
  return {text: shell === 'lost' ? 'Lost the shell. Reconnecting' : 'Starting the shell'};
}
