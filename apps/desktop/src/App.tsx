import { Activity as ActivityIcon, Archive, ChartPie, Copy, FileStack, HeartPulse, House, Layers, PackageX, Settings, ShieldCheck, Sparkles } from "lucide-react";
import { useEffect, useRef } from "react";
import { CleanupFlow } from "./components/CleanupFlow";
import { Notice } from "./components/ui";
import { api } from "./lib/api";
import { type Page, connect, useApp } from "./lib/store";
import { Analyzer } from "./pages/Analyzer";
import { Clean } from "./pages/Clean";
import { Duplicates } from "./pages/Duplicates";
import { LargeFiles } from "./pages/LargeFiles";
import { Activity, Health, Quarantine, SettingsPage } from "./pages/Library";
import { Overview } from "./pages/Overview";

type Item = [Page, string, typeof House];
const sections: Item[][] = [
  [["overview", "Overview", House]],
  [["smart", "Smart Clean", Sparkles], ["deep", "Deep Clean", Layers], ["leftovers", "App Leftovers", PackageX]],
  [["analyzer", "Storage Analyzer", ChartPie], ["large", "Large Files", FileStack], ["duplicates", "Duplicates", Copy], ["health", "Disk Health", HeartPulse]],
  [["quarantine", "Quarantine", Archive], ["activity", "Activity", ActivityIcon], ["settings", "Settings", Settings]],
];

function useTheme() {
  const theme = useApp((s) => s.theme);
  useEffect(() => {
    const dark = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = theme === "system" ? (dark.matches ? "dark" : "light") : theme;
    };
    apply();
    dark.addEventListener("change", apply);
    return () => dark.removeEventListener("change", apply);
  }, [theme]);
}

export function App() {
  const { page, go, notice, notify, setTheme, touch } = useApp();
  const main = useRef<HTMLElement>(null);
  useTheme();
  useEffect(() => {
    api.settings().then((s) => setTheme(s.theme), () => undefined);
    const stop = connect();
    return () => void stop.then((f) => f());
  }, [setTheme]);
  // Coming back from another program: apps may have closed, space and drives may have changed.
  useEffect(() => {
    window.addEventListener("focus", touch);
    return () => window.removeEventListener("focus", touch);
  }, [touch]);
  useEffect(() => {
    if (main.current) main.current.scrollTop = 0;
  }, [page]);
  return (
    <div className="flex h-full">
      <nav aria-label="Main" className="flex w-56 shrink-0 flex-col overflow-y-auto border-r border-line bg-surface px-3 py-5">
        <div className="mb-5 flex items-center gap-2.5 px-2 text-lg font-semibold tracking-tight">
          <ShieldCheck size={24} className="text-accent" /> Cleanzo
        </div>
        {sections.map((items, i) => (
          <ul key={i} className={i > 0 ? "mt-3 border-t border-line pt-3" : ""}>
            {items.map(([id, label, Icon]) => (
              <li key={id}>
                <button
                  type="button"
                  aria-current={page === id ? "page" : undefined}
                  onClick={() => go(id)}
                  className={`flex h-9 w-full items-center gap-3 rounded-lg px-2.5 text-left ${page === id ? "bg-accent-soft font-semibold text-accent" : "hover:bg-sunken"}`}
                >
                  <Icon size={18} /> {label}
                </button>
              </li>
            ))}
          </ul>
        ))}
      </nav>
      <main ref={main} className="min-w-0 flex-1 overflow-y-auto px-8 py-7">
        <div className="mx-auto max-w-5xl">
          {notice && <Notice tone={notice.tone} onClose={() => notify(null)}>{notice.text}</Notice>}
          {page === "overview" && <Overview />}
          {(page === "smart" || page === "deep" || page === "leftovers") && <Clean key={page} kind={page} />}
          {page === "analyzer" && <Analyzer />}
          {page === "large" && <LargeFiles />}
          {page === "duplicates" && <Duplicates />}
          {page === "health" && <Health />}
          {page === "quarantine" && <Quarantine />}
          {page === "activity" && <Activity />}
          {page === "settings" && <SettingsPage />}
        </div>
      </main>
      <CleanupFlow />
    </div>
  );
}
