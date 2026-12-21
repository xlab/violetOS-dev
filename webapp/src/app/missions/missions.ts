import {REPOSITORY, type MissionBrief} from '../agent/prompts';

export interface Mission extends MissionBrief {
  points: number;
  summary: string;
  /** '' when the issue has no such part. */
  problem: string;
}

/** An issue as GitHub's API gives it. In docs/missions.json labels are plain words. */
interface Issue {
  number: number;
  title: string;
  state: string;
  body: string | null;
  labels: (string | {name: string})[];
  pull_request?: unknown;
}

const KINDS = {'mission:app': 'app', 'mission:os': 'os', 'mission:security': 'security'} as const;

/** The text under a "## name" heading, on one line. */
function section(body: string, name: string): string {
  const lines = body.split(/\r?\n/);
  const start = lines.findIndex(line => line.trim() === `## ${name}`);
  if (start < 0) return '';
  const rest = lines.slice(start + 1);
  const end = rest.findIndex(line => line.startsWith('## '));
  return rest
    .slice(0, end < 0 ? undefined : end)
    .map(line => line.trim())
    .filter(Boolean)
    .join(' ');
}

/** The open missions among some issues, most points first. */
export function missionsIn(issues: readonly Issue[]): Mission[] {
  return issues
    .flatMap((issue): Mission[] => {
      const labels = issue.labels.map(label => (typeof label === 'string' ? label : label.name));
      const kind = labels.map(label => KINDS[label as keyof typeof KINDS]).find(Boolean);
      if (!kind || !labels.includes('mission') || issue.state !== 'open' || issue.pull_request) return [];
      const body = issue.body ?? '';
      const summary = section(body, 'Summary');
      const goal = section(body, 'Goal') || section(body, 'The Mission') || summary;
      return [
        {
          number: issue.number,
          title: issue.title.replace(/^\[Mission\]\s*/i, ''),
          kind,
          points: parseInt(section(body, 'Points'), 10) || 0,
          summary: summary || goal,
          problem: section(body, 'The Problem'),
          goal,
        },
      ];
    })
    .sort((a, b) => b.points - a.points);
}

/** Asks GitHub for the open missions. Without an account it answers 60 times an hour. */
export async function fetchMissions(): Promise<Mission[]> {
  const address = `${REPOSITORY.replace('github.com', 'api.github.com/repos')}/issues?state=open&labels=mission&per_page=100`;
  const issues: Issue[] = [];
  for (let page = 1; page <= 20; page++) {
    const response = await fetch(`${address}&page=${page}`, {headers: {Accept: 'application/vnd.github+json'}, signal: AbortSignal.timeout(12_000)});
    if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
    issues.push(...((await response.json()) as Issue[]));
    if (!response.headers.get('Link')?.includes('rel="next"')) break;
  }
  return missionsIn(issues);
}

/** Which of the drawn scenes stands for a mission (MissionArtwork.swift). */
export function sceneOf({title, summary}: Mission): number {
  const text = `${title} ${summary}`.toLowerCase();
  const scenes = [/prompt|consent/, /screen|surface/, /sandbox|isolation/, /file|folder|storage/, /sensor|frame|parser/];
  const found = scenes.findIndex(words => words.test(text));
  return found < 0 ? scenes.length : found;
}
