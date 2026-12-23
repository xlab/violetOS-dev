import {ShoppingBag} from 'lucide-react';
import {REPOSITORY} from '../agent/prompts';
import {OutLink} from '../ui/out-link';
import {TinyArm, WHAT_TINYARM_IS} from '../ui/sources';

const SHOP = 'https://tellviolet.com/';

/** How the phone in this page relates to a real one. */
export function VioletPage() {
  return (
    <div className="app-scroll">
      <div className="app-column app-prose">
        <h1>Violet</h1>
        <p className="app-lead">The phone in this page is VioletOS itself, started in your browser. A Violet is a real phone that runs the same system.</p>
        <section>
          <h2>Here</h2>
          <p>
            <TinyArm />, {WHAT_TINYARM_IS}, starts VioletOS from its own boot image: the seL4 kernel, the services and the apps. It runs on this computer, and nothing of it
            runs on a server. Its disk is kept in this browser.
          </p>
        </section>
        <section>
          <h2>On a real Violet</h2>
          <p>VioletOS runs directly on the Moto G Pure and the Moto G Play 2024, with a real radio and battery. In this page those are stand-ins.</p>
        </section>
        <section>
          <h2>Connecting one</h2>
          <p>A web page cannot pair with a Violet. The Violet Agent app for the Mac does that, with a code you scan once, and sends the apps you build to the phone.</p>
        </section>
        <p className="app-links">
          <OutLink className="app-pill dark h34" href={SHOP}>
            tellviolet.com
          </OutLink>
          <OutLink className="app-pill h34" href={REPOSITORY}>
            VioletOS on GitHub
          </OutLink>
        </p>
      </div>
    </div>
  );
}

export function ShopPage() {
  return (
    <div className="app-shop">
      <ShoppingBag aria-hidden="true" />
      <h1>Shop Violet</h1>
      <p>The shop is at tellviolet.com. It opens in a new tab, and the phone keeps running here.</p>
      <OutLink className="app-pill dark h40" href={SHOP}>
        Open the shop
      </OutLink>
    </div>
  );
}
