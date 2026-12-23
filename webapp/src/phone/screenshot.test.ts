import {afterEach, expect, test, vi} from 'vitest';
import type {Machine} from '../machine/types';
import {saveScreenshot, SCREENSHOT_NAME} from './screenshot';

const machine = {frames: () => ({}), screenshot: async () => new Blob(['png'], {type: 'image/png'})} as unknown as Machine;
const share = vi.fn(async (_data: ShareData) => {});
const put = (name: string, value: unknown) => Object.defineProperty(navigator, name, {configurable: true, value});
let downloads: string[];

function phone(standalone: boolean) {
  downloads = [];
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
    downloads.push(this.download);
  });
  URL.createObjectURL = () => 'blob:1';
  put('standalone', standalone);
  put('canShare', () => true);
  put('share', share);
}
afterEach(() => {
  for (const name of ['standalone', 'canShare', 'share']) Reflect.deleteProperty(navigator, name);
  vi.restoreAllMocks();
  share.mockReset();
});

test('a screenshot is a download, also in a browser that could share it', async () => {
  phone(false);
  await saveScreenshot(machine);
  expect(downloads).toEqual([SCREENSHOT_NAME]);
  expect(share).not.toHaveBeenCalled();
});

test('from an iPhone’s Home Screen it is shared, because a download would take the page’s place', async () => {
  phone(true);
  await saveScreenshot(machine);
  expect(share.mock.lastCall![0].files![0]).toMatchObject({name: SCREENSHOT_NAME, type: 'image/png'});
  share.mockRejectedValueOnce(new DOMException('Abort due to cancellation of share.', 'AbortError'));
  await saveScreenshot(machine);
  share.mockRejectedValueOnce(new DOMException('', 'NotAllowedError'));
  await expect(saveScreenshot(machine)).rejects.toThrow('Couldn’t save the screenshot.');
  expect(downloads).toEqual([]);
});
