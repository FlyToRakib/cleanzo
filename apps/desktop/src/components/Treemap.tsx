import { hierarchy, treemap } from "d3-hierarchy";
import { useEffect, useRef, useState } from "react";
import { bytes } from "../lib/format";

export interface Tile {
  key: string;
  name: string;
  bytes: number;
  onOpen?: () => void;
}

const HEIGHT = 300;
const MAX_TILES = 40;

/** Area is proportional to size. The table next to it carries the same data for screen readers. */
export function Treemap({ tiles }: { tiles: Tile[] }) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  useEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(([e]) => e && setWidth(e.contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const sized = tiles.filter((t) => t.bytes > 0);
  const rest = sized.slice(MAX_TILES);
  const shown = sized.slice(0, MAX_TILES);
  // Leaving the small ones out would make everything else look bigger than it is.
  if (rest.length > 0) shown.push({ key: "rest", name: `${rest.length} smaller items`, bytes: rest.reduce((a, t) => a + t.bytes, 0) });
  const root = treemap<{ children?: Tile[] } | Tile>().size([width, HEIGHT]).paddingInner(3)(
    hierarchy<{ children?: Tile[] } | Tile>({ children: shown }).sum((d) => ("bytes" in d ? d.bytes : 0)),
  );
  return (
    <div ref={box} className="relative overflow-hidden rounded-lg" style={{ height: HEIGHT }}>
      {(shown.length > 0 ? root.leaves() : []).map((leaf, i) => {
        const t = leaf.data as Tile;
        const [w, h] = [leaf.x1 - leaf.x0, leaf.y1 - leaf.y0];
        // Labels switch colour where the tile gets too light, so contrast stays above 4.5 to 1.
        const strong = i < 3;
        const mix = strong ? 100 - i * 7 : Math.max(12, 42 - i * 4);
        return (
          <button
            key={t.key}
            type="button"
            disabled={!t.onOpen}
            onClick={t.onOpen}
            title={`${t.name}, ${bytes(t.bytes)}`}
            className={`absolute flex flex-col overflow-hidden rounded-[4px] p-2 text-left enabled:hover:brightness-110 ${strong ? "text-accent-ink" : "text-ink"}`}
            style={{ left: leaf.x0, top: leaf.y0, width: w, height: h, background: `color-mix(in oklab, var(--accent) ${mix}%, var(--surface))` }}
          >
            {w > 80 && h > 50 && (
              <>
                <span className="w-full truncate font-medium">{t.name}</span>
                <span className="nums w-full truncate text-xs">{bytes(t.bytes)}</span>
              </>
            )}
          </button>
        );
      })}
    </div>
  );
}
