import {act} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import type {Machine} from '../machine/types';
import {MachineContext} from '../machine/use-machine';
import {runInTerminal} from '../terminal/terminal-panes';
import type {Chat, Run} from './chat/chats';
import {Thread} from './chat/thread';
import {PageNote} from './shell/page-note';
import {WindowProvider} from './state/window';
import {useCopy} from './ui/copy';
import {Dialog} from './ui/dialog';

vi.mock('../terminal/terminal-panes', () => ({runInTerminal: vi.fn()}));
vi.mock('./ui/ring', () => ({Ring: () => null}));
vi.mock('./chat/composer', () => ({Composer: () => null}));
vi.mock('./chat/home', () => ({PhoneNote: () => null}));

let root: Root;
const render = (node: React.ReactNode) => act(async () => root.render(node));
const key = (name: string) => [...document.querySelectorAll<HTMLElement>('button, a')].find(button => button.textContent === name)!;

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  document.body.innerHTML = '<div></div>';
  root = createRoot(document.body.firstElementChild!);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test('Stop does not become the button that runs the command again', async () => {
  const run: Run = {id: 'r', command: 'rm x', output: '', cut: false, state: 'running', code: null, problem: ''};
  const thread = (state: Run['state']) => {
    const chat: Chat = {id: 'c', title: 'rm x', at: 0, runs: [{...run, state}]};
    return (
      <WindowProvider value={{layout: {mode: 'wide', sidebar: true, page: true, terminal: 'dock', phone: true}, act: () => {}}}>
        <Thread chat={chat} onSend={() => {}} />
      </WindowProvider>
    );
  };
  await render(thread('running'));
  const stop = key('Stop');
  await render(thread('stopped'));
  expect(stop.isConnected).toBe(false);
  const open = key('Open in terminal');
  open.dispatchEvent(new MouseEvent('click', {bubbles: true, detail: 2}));
  expect(runInTerminal).not.toHaveBeenCalled();
  open.dispatchEvent(new MouseEvent('click', {bubbles: true, detail: 1}));
  expect(runInTerminal).toHaveBeenCalledExactlyOnceWith('rm x');
});

test('a page that the phone opens gets a tab, or a note when the browser or a loop is in the way', async () => {
  vi.useFakeTimers({toFake: ['performance']});
  let ask!: (url: string) => void;
  const machine = {onOpenPage: (listener: typeof ask) => ((ask = listener), () => {})} as Machine;
  const tab = {opener: window} as unknown as Window;
  const open = vi.spyOn(window, 'open').mockReturnValue(tab);
  await render(<MachineContext value={machine}><PageNote /></MachineContext>);
  const link = () => document.querySelector('a');
  const page = async (url: string, after: number) => {
    vi.advanceTimersByTime(after);
    await act(async () => ask(url));
  };

  await page('https://example.com/device?code=AB-CD', 0);
  expect(open).toHaveBeenLastCalledWith('https://example.com/device?code=AB-CD', '_blank');
  expect([tab.opener, link()]).toEqual([null, null]);

  // In a loop: one tab, then only the note, for as long as it goes on.
  for (const n of [1, 2, 3]) await page(`https://example.com/${n}`, 600);
  expect(open).toHaveBeenCalledOnce();
  expect(link()!.href).toBe('https://example.com/3');
  await page('https://example.com/', 1000);
  expect([open.mock.calls.length, link()]).toEqual([2, null]);

  open.mockReturnValue(null);
  await page(`https://bank.example.${'a.'.repeat(50)}evil.example:8443/sign-in?next=1#now`, 1000);
  expect([link()!.target, link()!.rel]).toEqual(['_blank', 'noopener noreferrer']);
  const text = document.querySelector('.app-page-note-text')!.textContent!;
  expect(text).toMatch(/…[a.]+\.evil\.example:8443\/sign-in\?next=1#now$/);
  expect(text).not.toContain('bank');
  expect(document.activeElement).toBe(document.body);
  await act(async () => key('Open').click());
  expect(link()).toBeNull();

  await page('https://example.com/', 1000);
  expect(document.querySelector('small')).toBeNull();
  await act(async () => document.querySelector<HTMLElement>('[aria-label="Close"]')!.click());
  expect(link()).toBeNull();
});

test('copying says so when the page has no clipboard', async () => {
  vi.stubGlobal('navigator', {});
  function Copier() {
    const {copied, copy} = useCopy();
    return <button onClick={() => void copy('x')}>{String(copied)}</button>;
  }
  await render(<Copier />);
  await act(async () => key('null').click());
  expect(key('false')).toBeDefined();
});

test('a dialog closes before it goes, so that the browser gives the focus back', async () => {
  const calls: string[] = [];
  HTMLDialogElement.prototype.showModal = () => void calls.push('open');
  HTMLDialogElement.prototype.close = () => void calls.push('close');
  const onCancel = vi.fn();
  await render(<Dialog title="Erase?" action="Erase" onDone={() => {}} onCancel={onCancel}>…</Dialog>);
  document.querySelector('dialog')!.dispatchEvent(new Event('cancel', {cancelable: true}));
  expect(onCancel).toHaveBeenCalledOnce();
  await render(null);
  expect(calls).toEqual(['open', 'close']);
});
