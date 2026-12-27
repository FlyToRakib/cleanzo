import { useEffect, useState } from "react";
import { message, useApp } from "./store";

/**
 * Load data on mount, when `key` changes and after stored data changes. With `keep`, the previous
 * answer stays on screen until the next one arrives, so lists do not flicker.
 */
export function useLoad<T>(load: () => Promise<T>, key: string, keep = false): { data: T | undefined; error: string | undefined } {
  const revision = useApp((s) => s.revision);
  const [state, setState] = useState<{ key: string; data?: T; error?: string }>({ key });
  useEffect(() => {
    let live = true;
    load().then(
      (data) => live && setState({ key, data }),
      (e) => live && setState({ key, error: message(e) }),
    );
    return () => {
      live = false;
    };
    // `key` stands for everything `load` depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, revision]);
  return keep || state.key === key ? { data: state.data, error: state.error } : { data: undefined, error: undefined };
}
