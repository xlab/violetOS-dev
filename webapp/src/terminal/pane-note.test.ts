import {describe, expect, it} from 'vitest';
import {paneNote} from './pane-note';

const running = {phase: 'running', detail: '', shell: 'connected'} as const;
const idle = {status: 'idle', code: null, problem: ''} as const;

describe('paneNote', () => {
  it('speaks of the phone before the shell', () => {
    const ended = {status: 'ended', code: 1, problem: ''} as const;
    expect(paneNote(ended, {phase: 'off', detail: '', shell: 'waiting'})).toEqual({
      text: 'The phone is off',
      action: {label: 'Start', does: 'start-phone'},
    });
    expect(paneNote(idle, {phase: 'failed', detail: 'No memory', shell: 'missing'})?.text).toBe('No memory');
  });

  it('says nothing over a shell that answers', () => {
    expect(paneNote({...idle, status: 'live'}, running)).toBeNull();
  });

  it('says why there is no shell, when that is known', () => {
    expect(paneNote(idle, {...running, shell: 'lost'})?.text).toBe('Lost the shell. Reconnecting');
    expect(paneNote({...idle, problem: 'It does not answer.'}, {...running, shell: 'lost'})?.text).toBe(
      'It does not answer. Trying again',
    );
    expect(paneNote({...idle, problem: 'Home is busy'}, running)?.text).toBe('Home is busy. Trying again');
    expect(paneNote({...idle, problem: 'This phone has no shell.'}, {...running, shell: 'missing'})?.text).not.toContain(
      'Trying again',
    );
  });

  it('names a code only when the shell failed', () => {
    expect(paneNote({...idle, status: 'ended', code: 0}, running)?.text).toBe('Shell ended');
    expect(paneNote({...idle, status: 'ended', code: 7}, running)?.text).toBe('Shell ended with code 7');
  });
});
