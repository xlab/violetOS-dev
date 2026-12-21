import {act} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import {runInTerminal} from '../terminal/terminal-panes';
import type {Chat, Run} from './chat/chats';
import {Thread} from './chat/thread';
import {WindowProvider} from './state/window';
import {useCopy} from './ui/copy';
import {Dialog} from './ui/dialog';

vi.mock('../terminal/terminal-panes', () => ({runInTerminal: vi.fn()}));
vi.mock('./ui/ring', () => ({Ring: () => null}));
vi.mock('./chat/composer', () => ({Composer: () => null}));
vi.mock('./chat/home', () => ({PhoneNote: () => null}));

let root: Root;
const render = (node: React.ReactNode) => act(async () => root.render(node));
const key = (name: string) => [...document.querySelectorAll('button')].find(button => button.textContent === name)!;

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  document.body.innerHTML = '<div></div>';
  root = createRoot(document.body.firstElementChild!);
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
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
