import {describe, expect, it} from 'vitest';
import {missionPrompt} from '../agent/prompts';
import art from './art.json';
import bundled from './bundled.json';
import {missionsIn, sceneOf} from './missions';

const issue = {
  number: 7,
  title: '[Mission] Tuner',
  state: 'open',
  labels: ['mission', 'mission:app'],
  body: '## Summary\r\nTune a guitar.\r\n\r\n## Points\r\n150\r\n\r\n## The Mission\r\nListen,\r\nthen show the note.\r\n\r\n## Hints\r\nnone',
};

describe('missionsIn', () => {
  it('reads an issue with plain or named labels', () => {
    const named = {...issue, number: 8, labels: [{name: 'mission'}, {name: 'mission:security'}]};
    expect(missionsIn([issue, named])).toEqual([
      {number: 7, title: 'Tuner', kind: 'app', points: 150, summary: 'Tune a guitar.', problem: '', goal: 'Listen, then show the note.'},
      expect.objectContaining({number: 8, kind: 'security'}),
    ]);
  });

  it('leaves out closed ones, pull requests and what is no mission', () => {
    expect(
      missionsIn([
        {...issue, state: 'closed'},
        {...issue, pull_request: {}},
        {...issue, labels: ['mission']},
        {...issue, labels: ['mission:app']},
        {...issue, body: null, labels: []},
      ]),
    ).toEqual([]);
  });

  it('puts the most points first', () => {
    const more = {...issue, number: 9, body: '## Points\n300'};
    expect(missionsIn([issue, more]).map(mission => mission.number)).toEqual([9, 7]);
  });
});

describe('the bundled missions', () => {
  const missions = missionsIn(bundled.issues);

  it('are all complete', () => {
    expect(missions).toHaveLength(bundled.issues.length);
    for (const mission of missions) {
      expect(mission.points, mission.title).toBeGreaterThan(0);
      expect(mission.goal.length, mission.title).toBeGreaterThan(20);
      expect(art[sceneOf(mission)], mission.title).toBeDefined();
    }
  });

  it('name their issue in the prompt', () => {
    const prompt = missionPrompt(missions[0]);
    expect(prompt).toContain(`https://github.com/Immortal-Protocols/VioletOS/issues/${missions[0].number}`);
    expect(prompt).toContain(missions[0].goal);
  });
});
