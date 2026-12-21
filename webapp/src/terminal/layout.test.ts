import {describe, expect, it} from 'vitest';
import {boxes, hasRoom, newPaneId, paneIds, parseLayout, ratioAt, removePane, setRatio, splitPane, type Layout} from './layout';

const area = {left: 0, top: 0, width: 801, height: 601};
const three: Layout = splitPane(splitPane({pane: '1'}, '1', '2', 'right'), '2', '3', 'down');

describe('layout', () => {
  it('fills the area without gaps or overlaps', () => {
    const {panes, dividers} = boxes(setRatio(three, 'b', 0.3), area);
    expect(panes.get('1')).toEqual({left: 0, top: 0, width: 400, height: 601});
    expect(panes.get('2')).toEqual({left: 401, top: 0, width: 400, height: 180});
    expect(panes.get('3')).toEqual({left: 401, top: 181, width: 400, height: 420});
    expect(dividers.map(divider => divider.path)).toEqual(['', 'b']);
  });

  it('gives the place of a closed pane to its neighbour', () => {
    const left = removePane(three, '2')!;
    expect(paneIds(left)).toEqual(['1', '3']);
    expect(boxes(left, area).panes.get('3')).toEqual({left: 401, top: 0, width: 400, height: 601});
    expect(removePane({pane: '1'}, '1')).toBeNull();
  });

  it('uses the number of a closed pane again', () => {
    expect(newPaneId(three)).toBe('4');
    expect(newPaneId(removePane(three, '2'))).toBe('2');
  });

  it('keeps both sides of a divider usable', () => {
    const [divider] = boxes(three, area).dividers;
    expect(ratioAt(divider, 200, 0)).toBeCloseTo(0.25, 2);
    expect(ratioAt(divider, -50, 0) * area.width).toBeCloseTo(140);
    expect(ratioAt(divider, 5000, 0)).toBeCloseTo(1 - 140 / 801);
    const tight = {...divider, area: {...area, width: 200}};
    expect(ratioAt(tight, 10, 0)).toBe(0.5);
    expect(hasRoom({...area, width: 200}, 'right')).toBe(false);
  });

  it('reads back what it wrote and refuses anything else', () => {
    expect(parseLayout(JSON.parse(JSON.stringify(three)))).toEqual(three);
    const nine = Array.from({length: 8}, (_, at) => String(at + 2)).reduce<Layout>(
      (layout, id) => splitPane(layout, '1', id, 'down'),
      {pane: '1'},
    );
    for (const bad of [
      null,
      {},
      {pane: 1},
      {pane: 'x'},
      {split: 'left', ratio: 0.5, a: {pane: '1'}, b: {pane: '2'}},
      {split: 'right', ratio: 0, a: {pane: '1'}, b: {pane: '2'}},
      {split: 'right', ratio: 0.5, a: {pane: '1'}, b: {pane: '1'}},
      {split: 'right', ratio: 0.5, a: {pane: '1'}},
      nine,
    ])
      expect(parseLayout(bad)).toBeNull();
  });
});
