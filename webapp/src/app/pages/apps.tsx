import {Cpu} from 'lucide-react';
import {useRef, useState} from 'react';
import type {PhoneApp} from '../../machine/types';
import {useMachine, useMachineState} from '../../machine/use-machine';
import {useWindow} from '../state/window';

const GLYPHS = Object.fromEntries(
  Object.entries(import.meta.glob<string>('../art/*.png', {eager: true, query: '?url', import: 'default'})).map(([path, url]) => [path.match(/([^/]+)\.png$/)![1], url]),
);

/** The image's games; Arcade is where the phone keeps them. */
const GAMES = ['hypernova', 'moonlander', 'meld', 'chess', 'arcade'];
/** Programs that test the system. They come last. */
const TESTS = ['abi64', 'c64'];

const ABOUT: Record<string, string> = {
  hypernova: 'A bullet-hell space shooter, drawn by the phone itself.',
  chess: 'Against a friend on one phone, or against the phone.',
};

export function AppsPage() {
  const apps = useMachineState(state => state.apps);
  const test = (app: PhoneApp) => Number(TESTS.includes(app.name));
  const sorted = apps.filter(app => app.name !== 'home').sort((a, b) => test(a) - test(b) || a.title.localeCompare(b.title));
  return <Gallery title="Apps" apps={sorted} verb="Open" />;
}

export function GamesPage() {
  const apps = useMachineState(state => state.apps);
  const games = GAMES.flatMap(name => apps.find(app => app.name === name) ?? []);
  const featured = games.find(app => ABOUT[app.name]);
  return <Gallery title="Games" apps={games.filter(app => app !== featured)} featured={featured} heading="All games" verb="Play" />;
}

interface GalleryProps {
  title: string;
  apps: readonly PhoneApp[];
  featured?: PhoneApp;
  heading?: string;
  verb: string;
}

function Gallery({title, apps, featured, heading, verb}: GalleryProps) {
  const machine = useMachine();
  const {act} = useWindow();
  const [problem, setProblem] = useState('');
  const page = useRef<HTMLDivElement>(null);
  const open = async (app: PhoneApp) => {
    setProblem('');
    act('show-phone');
    await machine.launch(app.name).catch((error: unknown) => {
      setProblem(`Couldn’t open ${app.title}. ${error instanceof Error ? error.message : ''}`.trim());
      if (page.current) act({tab: 'chat'}); // in a small window the phone took this page's place
    });
  };
  return (
    <div ref={page} className="app-scroll">
      <div className="app-column">
        <h1>{title}</h1>
        {problem && (
          <p className="app-run-note problem" role="alert">
            {problem}
          </p>
        )}
        {!apps.length && !featured && <NoApps />}
        {featured && (
          <button type="button" className="app-featured" onClick={() => void open(featured)}>
            <span className="app-featured-words">
              <small>Featured</small>
              <strong>{featured.title}</strong>
              <span>{ABOUT[featured.name]}</span>
              <span className="app-pill dark h34">{verb}</span>
            </span>
            <Glyph name={featured.name} />
          </button>
        )}
        {heading && apps.length > 0 && <h2>{heading}</h2>}
        <ul className="app-posters">
          {apps.map(app => (
            <li key={app.name}>
              <button type="button" onClick={() => void open(app)} aria-label={`${verb} ${app.title}, ${stateOf(app).toLowerCase()}`}>
                <Glyph name={app.name} />
                <span className="app-poster-words">
                  <strong>{app.title}</strong>
                  <small data-running={app.running || undefined}>{stateOf(app)}</small>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

function stateOf(app: PhoneApp): string {
  if (app.front) return 'On the screen';
  if (app.running) return 'Running';
  return TESTS.includes(app.name) ? 'System test' : 'Built in';
}

/** The app's picture on the phone's Home, in the ink of the page. */
function Glyph({name}: {name: string}) {
  const url = GLYPHS[name];
  return (
    <span className="app-glyph" aria-hidden="true">
      {url ? <i style={{maskImage: `url(${url})`}} /> : name === 'agent' ? <i className="ring" /> : <Cpu />}
    </span>
  );
}

function NoApps() {
  const machine = useMachine();
  const phase = useMachineState(state => state.phase);
  const off = phase === 'off' || phase === 'failed';
  return (
    <div className="app-empty">
      <p>{off ? 'The apps are on the phone, and the phone is off.' : 'The phone is starting. Its apps show here when it is up.'}</p>
      {off && (
        <button type="button" className="app-pill dark h34" onClick={() => void machine.start().catch(() => {})}>
          Start the phone
        </button>
      )}
    </div>
  );
}
