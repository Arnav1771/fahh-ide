import { useEffect, useMemo, useState } from "react";
import { FileCode, AlertTriangle, Terminal, GitBranch, FolderGit2 } from "lucide-react";
import { useFileStore } from "../../store/fileStore";
import { flattenTree } from "../../lib/quickOpen";

interface MentionMenuProps {
  query: string;
  /** The mention text to insert into the prompt, e.g. "@file App.tsx". */
  onSelect: (label: string) => void;
  onClose: () => void;
  position?: { top: number; left: number };
}

interface MentionOption {
  id: string;
  type: "file" | "problems" | "terminal" | "git" | "codebase";
  label: string;
  detail: string;
  icon: typeof FileCode;
}

export function MentionMenu({ query, onSelect, onClose }: MentionMenuProps) {
  const tree = useFileStore((s) => s.tree);
  const [selectedIndex, setSelectedIndex] = useState(0);

  const fileOptions = useMemo<MentionOption[]>(() => {
    // every file: the query filters below, then the list is cut (cutting first hid most files)
    return flattenTree(tree).map((f) => ({
      id: f.path,
      type: "file" as const,
      label: `@file ${f.name}`,
      detail: f.folder,
      icon: FileCode,
    }));
  }, [tree]);

  const staticOptions: MentionOption[] = [
    {
      id: "problems",
      type: "problems",
      label: "@problems",
      detail: "Active LSP diagnostics, compiler & linter errors",
      icon: AlertTriangle,
    },
    {
      id: "terminal",
      type: "terminal",
      label: "@terminal",
      detail: "Recent stdout, stderr, and command outputs",
      icon: Terminal,
    },
    {
      id: "codebase",
      type: "codebase",
      label: "@codebase",
      detail: "Workspace directory map and architectural overview",
      icon: FolderGit2,
    },
    {
      id: "git",
      type: "git",
      label: "@git",
      detail: "Active branch, staged and unstaged diffs",
      icon: GitBranch,
    },
  ];

  const allOptions = useMemo(() => [...staticOptions, ...fileOptions], [fileOptions]);

  const filteredOptions = useMemo(() => {
    const q = query.toLowerCase().replace(/^@/, "").trim();
    if (!q) return allOptions.slice(0, 8);
    return allOptions
      .filter((opt) => opt.label.toLowerCase().includes(q) || opt.detail.toLowerCase().includes(q))
      .slice(0, 8);
  }, [allOptions, query]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [filteredOptions]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((i) => (filteredOptions.length > 0 ? (i + 1) % filteredOptions.length : 0));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((i) => (filteredOptions.length > 0 ? (i - 1 + filteredOptions.length) % filteredOptions.length : 0));
      } else if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        if (filteredOptions[selectedIndex]) {
          const item = filteredOptions[selectedIndex];
          onSelect(item.label);
        }
      } else if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [filteredOptions, selectedIndex, onSelect, onClose]);

  if (filteredOptions.length === 0) return null;

  return (
    <div className="absolute bottom-full mb-1 left-0 z-50 w-72 max-h-60 overflow-y-auto rounded-lg bg-fahh-sidebar border border-fahh-accent/40 shadow-xl backdrop-blur-xl p-1 text-xs font-sans animate-in fade-in zoom-in-95 duration-100">
      <div className="px-2 py-1 text-[10px] uppercase tracking-wider font-semibold text-fahh-muted border-b border-fahh-surface">
        Context Mentions (@)
      </div>
      <div className="flex flex-col gap-0.5 mt-1">
        {filteredOptions.map((opt, idx) => {
          const Icon = opt.icon;
          const isSelected = idx === selectedIndex;
          return (
            <button
              type="button"
              key={opt.id}
              onClick={() => onSelect(opt.label)}
              onMouseEnter={() => setSelectedIndex(idx)}
              className={`flex items-center gap-2 px-2 py-1.5 rounded-md text-left transition-colors ${
                isSelected ? "bg-fahh-accent/20 text-fahh-text" : "text-fahh-muted hover:text-fahh-text"
              }`}
            >
              <Icon size={13} className={isSelected ? "text-fahh-accent" : "text-fahh-muted"} />
              <div className="flex-1 min-w-0">
                <div className="font-medium text-xs truncate">{opt.label}</div>
                <div className="text-[10px] text-fahh-muted truncate">{opt.detail}</div>
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}
