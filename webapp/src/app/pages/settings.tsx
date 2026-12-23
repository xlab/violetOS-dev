import {Contrast, Moon, Sun, type LucideIcon} from 'lucide-react';
import {useEffect, useState, type ReactNode} from 'react';
import {version} from '../../../package.json';
import {useMachine, useMachineState} from '../../machine/use-machine';
import {manifestUrl} from '../../vm/packs';
import {REPOSITORY} from '../agent/prompts';
import {appearance, autostart, ringPlace, usePref, type Appearance, type Pref, type RingPlace} from '../state/prefs';
import {Dialog} from '../ui/dialog';
import {OutLink, TextLink} from '../ui/out-link';
import {THIS_SITE, TINYARM, TrylleLogo, WHAT_TINYARM_IS} from '../ui/sources';

const SECTIONS = {Look, Phone, About} as const;
type Section = keyof typeof SECTIONS;

export function SettingsPage() {
  const [section, setSection] = useState<Section>('Look');
  const Body = SECTIONS[section];
  return (
    <div className="app-settings">
      <nav aria-label="Settings">
        <h2>Settings</h2>
        {(Object.keys(SECTIONS) as Section[]).map(name => (
          <button key={name} type="button" className="app-row" aria-current={name === section ? 'page' : undefined} onClick={() => setSection(name)}>
            {name}
          </button>
        ))}
      </nav>
      <div className="app-scroll">
        <div className="app-column">
          <h1>{section}</h1>
          <Body />
        </div>
      </div>
    </div>
  );
}

interface Option<T> {
  value: T;
  label: string;
  Icon?: LucideIcon;
}

const APPEARANCES: readonly Option<Appearance>[] = [
  {value: 'system', label: 'System', Icon: Contrast},
  {value: 'light', label: 'Light', Icon: Sun},
  {value: 'dark', label: 'Dark', Icon: Moon},
];
const RING_PLACES: readonly Option<RingPlace>[] = [
  {value: 'above', label: 'Above the answer'},
  {value: 'named', label: 'With its name'},
];

function Look() {
  return (
    <>
      <Setting title="Appearance">
        <Choice name="Appearance" source={appearance} options={APPEARANCES} />
      </Setting>
      <Setting title="The ring" note="Where a command’s answer starts in a chat.">
        <Choice name="The ring" source={ringPlace} options={RING_PLACES} />
      </Setting>
    </>
  );
}

function Phone() {
  const starts = usePref(autostart);
  return (
    <>
      <Setting title="Start with the page" note="VioletOS starts when you open this page.">
        <button type="button" role="switch" className="app-switch" aria-label="Start with the page" aria-checked={starts} onClick={() => autostart.set(!starts)} />
      </Setting>
      <Erase />
    </>
  );
}

function Erase() {
  const machine = useMachine();
  const off = useMachineState(state => state.phase === 'off' || state.phase === 'failed');
  const kept = useMachineState(state => state.kept);
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState('');
  const erase = async () => {
    setAsking(false);
    setSaid('Erasing…');
    try {
      if (!off) await machine.stop();
      await machine.eraseDisk();
      setSaid('Erased. The phone is off.');
    } catch (error) {
      setSaid(error instanceof Error ? error.message : 'The disk could not be erased.');
    }
  };
  return (
    <Setting title="Erase this phone" note={said || (kept ? 'Forgets the apps, files and settings on its disk in this browser.' : 'This browser is not keeping the phone’s files: what you do now is lost when you close it.')}>
      <button type="button" className="app-pill h32" onClick={() => setAsking(true)}>
        Erase…
      </button>
      {asking && (
        <Dialog title="Erase this phone?" action="Erase" danger onCancel={() => setAsking(false)} onDone={() => void erase()}>
          <p>Everything on the phone’s disk goes: installed apps, files, settings and the passcode.{off ? '' : ' The phone turns off first.'}</p>
        </Dialog>
      )}
    </Setting>
  );
}

function About() {
  const pack = useJson<{os?: {version?: string; commit?: string}; notices?: string}>(manifestUrl());
  const vm = useJson<{commit?: string}>('/vm/tinyarm-build.json');
  return (
    <>
      <dl className="app-facts">
        <Fact name="VioletOS.dev" value={`v${version}`} />
        <Fact name="VioletOS" value={pack && [pack.os?.version, pack.os?.commit?.slice(0, 8)].filter(Boolean).join(' · ')} />
        <Fact name="TinyARM" value={vm && [vm.commit, WHAT_TINYARM_IS].filter(Boolean).join(', ')} />
        <Fact name="Fonts" value="Nunito and JetBrains Mono, SIL Open Font License 1.1" />
      </dl>
      <p className="app-links">
        <OutLink className="app-pill h32" href={TINYARM}>
          <TrylleLogo />
          TinyARM Source
        </OutLink>
        <OutLink className="app-pill h32" href={THIS_SITE}>
          <TrylleLogo />
          VioletOS-Dev Source
        </OutLink>
      </p>
      <p className="app-links">
        <OutLink className="app-pill h32" href={REPOSITORY}>
          VioletOS on GitHub
        </OutLink>
        <OutLink className="app-pill h32" href="/licenses.txt">
          Licences of this page
        </OutLink>
        {pack?.notices && (
          <OutLink className="app-pill h32" href={new URL(pack.notices, manifestUrl()).href}>
            Licences of the phone’s image
          </OutLink>
        )}
      </p>
      <p className="app-disclaimer">
        VioletOS.dev is a community project made by <TextLink href="https://x.com/its_xlab">@its_xlab</TextLink>, the VioletOS trademark if any belongs to rightful owners!
      </p>
    </>
  );
}

function Fact({name, value}: {name: string; value: string | null | undefined}) {
  return (
    <div>
      <dt>{name}</dt>
      <dd>{value === undefined ? '' : value || 'Not on this server'}</dd>
    </div>
  );
}

function Setting({title, note, children}: {title: string; note?: string; children: ReactNode}) {
  return (
    <section className="app-setting">
      <div>
        <h2>{title}</h2>
        {note && <p>{note}</p>}
      </div>
      {children}
    </section>
  );
}

function Choice<T extends string>({name, source, options}: {name: string; source: Pref<T>; options: readonly Option<T>[]}) {
  const chosen = usePref(source);
  return (
    <div className="app-choice" role="radiogroup" aria-label={name}>
      {options.map(({value, label, Icon}) => (
        <label key={value}>
          <input type="radio" name={name} checked={value === chosen} onChange={() => source.set(value)} />
          {Icon && <Icon aria-hidden="true" />}
          {label}
        </label>
      ))}
    </div>
  );
}

/** A small JSON file of this server: undefined while it loads, null when there is none. */
function useJson<T>(url: string): T | null | undefined {
  const [value, setValue] = useState<T | null>();
  useEffect(() => {
    let wanted = true;
    fetch(url)
      .then(response => (response.ok ? (response.json() as Promise<T>) : null))
      .catch(() => null)
      .then(found => wanted && setValue(found));
    return () => {
      wanted = false;
    };
  }, [url]);
  return value;
}
