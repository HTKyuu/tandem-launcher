// The only file that knows @zag-js/vanilla. Zag brings the behavior of menus and
// the like: keys, focus, position and what screen readers are told.
import type { Machine, MachineSchema, Service } from "@zag-js/core";
import { normalizeProps, spreadProps, VanillaMachine } from "@zag-js/vanilla";

let lastId = 0;

/** Runs one machine on real elements. `machine` and `connect` are those of its
 * package. `draw` runs right away and after every change: it hands the elements
 * their `getSomethingProps()` with `put`. */
export function run<Schema extends MachineSchema, Api>(
  { machine, connect }: {
    machine: Machine<Schema>;
    connect: (service: Service<Schema>, normalize: typeof normalizeProps) => Api;
  },
  props: Partial<Schema["props"]>,
  draw: (api: Api) => void,
) {
  const running = new VanillaMachine<Schema>(machine, { ...props, id: String(++lastId) });
  const api = () => connect(running.service, normalizeProps);
  running.subscribe(() => draw(api()));
  running.start();
  draw(api());
  return {
    api,
    /** The other props stay as they are. It can't unset one: Zag skips those that
     * are `undefined`. */
    change: (props: Partial<Schema["props"]>) => running.updateProps(props),
    /** For elements that go: it also listens on the document. */
    stop: () => running.stop(),
  };
}

/** Sets attributes and listeners, in place of those from the last time. Styles
 * have to be objects: the content security policy blocks strings. */
export const put: (element: Element, props: Record<string, unknown>) => void = spreadProps;
