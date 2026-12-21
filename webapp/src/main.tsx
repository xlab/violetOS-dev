import {createRoot} from 'react-dom/client';
// first, so that every part's own styles come after the tokens
import './styles/tokens.css';
import {App} from './app/app';
import {missingForVm} from './app/state/browser';
import {machineWithoutVm} from './app/state/no-vm';
import {createPageMachine} from './machine/create';
import {MachineContext} from './machine/use-machine';

const root = createRoot(document.getElementById('root')!);
const missing = missingForVm();
// No StrictMode: its double mount would open the phone's disk twice.
(missing ? Promise.resolve(machineWithoutVm(missing)) : createPageMachine()).then(
  machine => {
    Object.assign(window, {violet: machine}); // for the console and tests
    root.render(
      <MachineContext value={machine}>
        <App />
      </MachineContext>,
    );
  },
  error => root.render(<pre style={{padding: 24, whiteSpace: 'pre-wrap'}}>{String(error?.stack ?? error)}</pre>),
);
