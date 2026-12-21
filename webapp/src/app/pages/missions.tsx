import {Check, Copy, RotateCw} from 'lucide-react';
import {useId, useState} from 'react';
import {issueUrl, missionPrompt, type StarterKind} from '../agent/prompts';
import art from '../missions/art.json';
import bundled from '../missions/bundled.json';
import {fetchMissions, missionsIn, sceneOf, type Mission} from '../missions/missions';
import {useCopy} from '../ui/copy';
import {OutLink} from '../ui/out-link';

const FILTERS: readonly [StarterKind | null, string][] = [
  [null, 'All'],
  ['app', 'Apps'],
  ['os', 'OS'],
  ['security', 'Security'],
];

const bundledOn = new Date(bundled.generated_at).toLocaleDateString('en', {day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC'});

export default function MissionsPage() {
  const [missions, setMissions] = useState(() => missionsIn(bundled.issues));
  const [source, setSource] = useState(`Bundled missions · ${bundledOn}`);
  const [asking, setAsking] = useState(false);
  const [kind, setKind] = useState<StarterKind | null>(null);
  const shown = missions.filter(mission => !kind || mission.kind === kind);

  const refresh = async () => {
    setAsking(true);
    try {
      const fresh = await fetchMissions();
      setMissions(fresh);
      setSource(`GitHub · ${fresh.length} open`);
    } catch {
      setSource(`GitHub did not answer · missions of ${bundledOn}`);
    }
    setAsking(false);
  };

  return (
    <div className="app-scroll">
      <div className="app-column">
        <h1>Missions</h1>
        <p className="app-lead">Open work on VioletOS. Copy one for your coding agent and build it from the public source.</p>
        <p className="app-missions-source" role="status">
          {asking ? 'Checking GitHub…' : source}
          <button type="button" className="app-plain-key" aria-label="Check GitHub for missions" title="Check GitHub for missions" disabled={asking} onClick={() => void refresh()}>
            <RotateCw aria-hidden="true" />
          </button>
        </p>
        <div className="app-filters">
          {FILTERS.map(([value, label]) => (
            <button key={label} type="button" aria-pressed={kind === value} onClick={() => setKind(value)}>
              {label}
            </button>
          ))}
          <span>{shown.reduce((sum, mission) => sum + mission.points, 0).toLocaleString('en')} pt to earn</span>
        </div>
        <ul className="app-missions">
          {shown.map(mission => (
            <MissionCard key={mission.number} mission={mission} />
          ))}
        </ul>
      </div>
    </div>
  );
}

function MissionCard({mission}: {mission: Mission}) {
  const [open, setOpen] = useState(false);
  const {copied, copy} = useCopy();
  const details = useId();
  return (
    <li>
      <button type="button" className="app-mission-face" aria-expanded={open} aria-controls={details} onClick={() => setOpen(!open)}>
        <Artwork scene={sceneOf(mission)} />
        <strong>{mission.title}</strong>
        <span>{mission.summary}</span>
      </button>
      {open && (
        <div id={details} className="app-mission-details">
          {mission.problem && (
            <section className="problem">
              <h3>The problem</h3>
              <p>{mission.problem}</p>
            </section>
          )}
          <section>
            <h3>What to build</h3>
            <p>{mission.goal}</p>
          </section>
          <OutLink className="app-pill h32" href={issueUrl(mission.number)}>
            View issue
          </OutLink>
        </div>
      )}
      <div className="app-mission-foot">
        <span>
          <b>{mission.points}</b> points
        </span>
        <button type="button" className="app-pill dark h34" aria-label={`Copy ${mission.title} for your agent`} onClick={() => void copy(missionPrompt(mission))}>
          {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
          {copied === false ? 'Couldn’t copy' : copied ? 'Copied' : 'Copy for your agent'}
        </button>
      </div>
    </li>
  );
}

function Artwork({scene}: {scene: number}) {
  return (
    <svg viewBox="0 0 300 150" aria-hidden="true" fill="none" strokeLinecap="round" strokeLinejoin="round">
      {art[scene].map((stroke, index) => (
        <path key={index} d={stroke.d} strokeWidth={stroke.width} stroke={stroke.accent ? '#a37adb' : 'currentColor'} opacity={stroke.width < 1.5 ? 0.35 : 0.85} />
      ))}
    </svg>
  );
}
