import {SCREEN_WIDTH, type Machine} from '../machine/types';
import {EDGE, EdgeSwipe} from './edge-swipe';
import {Contacts, Fingers, Pinch} from './fingers';
import {clamp, toGuest, type Point} from './geometry';
import {ScrollTouch, wheelPixels} from './scroll-touch';
import type {Grip} from './slide';

/** USB HID usages. The phone's text fields have one delete, Backspace. */
const KEYS: Record<string, number> = {
  Enter: 0x28,
  Escape: 0x29,
  Backspace: 0x2a,
  Delete: 0x2a,
  Tab: 0x2b,
  ArrowRight: 0x4f,
  ArrowLeft: 0x50,
  ArrowDown: 0x51,
  ArrowUp: 0x52,
};

/** Safari's trackpad pinch; other browsers send a wheel event with ctrlKey. */
interface GestureEvent extends UIEvent {
  scale: number;
}

export interface ScreenInput {
  /** Once per animation frame: sends the moves, ends scrolls. */
  tick(now: number): void;
  detach(): void;
}

/**
 * Sends what happens on the screen to the phone. `screen` takes pointers and the
 * wheel. `typing` is a text field over it that has the focus instead of it:
 * only a text field gets dead keys, input methods and paste. `drawer` gives what a
 * swipe from the right edge pulls, in full screen, else null.
 */
export function attachScreenInput(
  screen: HTMLElement,
  typing: HTMLTextAreaElement,
  machine: Machine,
  onProblem: (error: unknown) => void,
  drawer: () => Grip | null = () => null,
): ScreenInput {
  const contacts = new Contacts(machine);
  const fingers = new Fingers(contacts);
  const pinch = new Pinch(contacts);
  const scroll = new ScrollTouch((state, x, y) => contacts.contact(0, x, y, state));
  const off = new AbortController();
  const on = <E extends Event>(target: EventTarget, types: string, handle: (event: E) => void) => {
    for (const type of types.split(' '))
      target.addEventListener(type, handle as EventListener, {signal: off.signal, passive: false});
  };
  const guest = ([x, y]: Point) => toGuest(x, y, screen.getBoundingClientRect());
  const onPage = (event: MouseEvent): Point => [event.clientX, event.clientY];
  const at = (event: MouseEvent) => guest(onPage(event));
  const liftWheel = () => {
    scroll.lift();
    pinch.lift();
  };
  const press = (pointer: number, from: Point, two: boolean) => {
    if (!machine.getState().touchReady) return false;
    liftWheel(); // its fingers are the phone's first ones
    return fingers.press(pointer, guest(from), two);
  };
  const edge = new EdgeSwipe({
    press: (pointer, from) => void press(pointer, from, false),
    move: (pointer, to) => fingers.move(pointer, guest(to), false),
    lift: pointer => fingers.lift(pointer),
  });
  const letGo = () => {
    liftWheel();
    edge.forget();
    fingers.liftAll();
  };
  const capture = (pointer: number) => {
    try {
      screen.setPointerCapture(pointer);
    } catch {
      // The pointer is gone already; its pointerup follows.
    }
  };

  on<PointerEvent>(screen, 'pointerdown', event => {
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    // A touch brings no keyboard: the phone draws its own.
    if (event.pointerType !== 'touch') typing.focus({preventScroll: true});
    if (!edge.release()) return;
    const grip = drawer();
    if (grip && !fingers.any && event.pointerType === 'touch' && event.clientX >= innerWidth - EDGE) {
      edge.hold(event.pointerId, onPage(event), performance.now(), grip);
      return capture(event.pointerId);
    }
    if (press(event.pointerId, onPage(event), event.altKey)) capture(event.pointerId);
  });
  on<PointerEvent>(screen, 'pointermove', event => {
    if (edge.move(event.pointerId, onPage(event), performance.now())) return;
    if (fingers.any) fingers.move(event.pointerId, at(event), event.altKey);
  });
  on<PointerEvent>(screen, 'pointerup', event => {
    if (edge.lift(event.pointerId, onPage(event), performance.now())) return;
    fingers.move(event.pointerId, at(event), event.altKey);
    fingers.lift(event.pointerId);
  });
  on<PointerEvent>(screen, 'pointercancel lostpointercapture', event => {
    if (!edge.drop(event.pointerId)) fingers.lift(event.pointerId);
  });
  on(screen, 'pointerleave', liftWheel);
  // The focus stays where pointerdown put it, and a long press opens no menu.
  on(screen, 'mousedown contextmenu dragstart', event => event.preventDefault());

  on<WheelEvent>(screen, 'wheel', event => {
    event.preventDefault();
    if (fingers.any || !machine.getState().touchReady) return;
    const now = performance.now();
    if (event.ctrlKey) {
      scroll.lift();
      return pinch.zoom(Math.exp(-clamp(event.deltaY, -25, 25) / 100), now);
    }
    pinch.lift();
    const {width, height} = screen.getBoundingClientRect();
    const pixels = (delta: number) => wheelPixels(delta, event.deltaMode, height, SCREEN_WIDTH / width);
    scroll.wheel(at(event), -pixels(event.deltaX), -pixels(event.deltaY), now);
  });
  let scale = 1;
  on<GestureEvent>(screen, 'gesturestart gesturechange gestureend', event => {
    event.preventDefault();
    if (event.type === 'gesturestart') scale = 1;
    if (event.type === 'gestureend') return pinch.lift();
    if (fingers.any || !machine.getState().touchReady) return; // on a touch screen the fingers do it
    scroll.lift();
    pinch.zoom(event.scale / scale, performance.now());
    scale = event.scale;
  });

  let unanswered = 0;
  const send = (work: Promise<void>) => {
    unanswered++;
    void work.catch(onProblem).finally(() => unanswered--);
  };
  let composing = false;
  const sendText = () => {
    const text = typing.value;
    typing.value = '';
    if (text && machine.getState().commandsReady) send(machine.type(text));
  };
  on<KeyboardEvent>(typing, 'keydown', event => {
    if (event.metaKey || event.ctrlKey || composing || event.isComposing || event.keyCode === 229) return;
    if (!machine.getState().commandsReady) return;
    // Shift+Tab is the way out of the screen.
    if (event.key === 'Tab' && event.shiftKey) return;
    // A held key must not fill the queue of a phone that is slower than it.
    if (event.repeat && unanswered > 1) return event.preventDefault();
    const usage = KEYS[event.key];
    if (usage === undefined) return;
    event.preventDefault();
    send(machine.key(usage));
  });
  on(typing, 'compositionstart', () => {
    composing = true;
    typing.dataset.composing = '';
  });
  on(typing, 'compositionend', () => {
    composing = false;
    delete typing.dataset.composing;
    sendText();
  });
  on(typing, 'input', () => {
    if (!composing) sendText();
  });
  on<ClipboardEvent>(typing, 'paste', event => {
    event.preventDefault();
    const text = event.clipboardData?.getData('text/plain').replace(/\r\n?/g, '\n');
    if (text && machine.getState().commandsReady) send(machine.type(text));
  });

  on(window, 'blur pagehide', letGo);
  on(document, 'visibilitychange', () => {
    if (document.hidden) letGo();
  });

  return {
    tick(now) {
      scroll.tick(now);
      pinch.tick(now);
      contacts.flush();
      edge.tick(now);
    },
    detach() {
      letGo();
      off.abort();
    },
  };
}
