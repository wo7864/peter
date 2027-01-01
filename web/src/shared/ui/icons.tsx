import {
  ArrowDown, ArrowUp, Bell, History, House, Briefcase, Calendar, Check, ChevronDown, ChevronLeft, ChevronRight, Clock, Columns2, Ellipsis, FileText, Folder, Gamepad2, GitCompare, Globe, Layers, Mic, Minus, Pin, Search, ArrowUpToLine,
  Copy, ExternalLink, Wallet, ChartColumn, MessageCircle, MessagesSquare, PanelLeft, PanelRight, Plus, RotateCw, Settings, Smartphone, Square, SquarePen, Terminal, TriangleAlert, Wrench, X, Sun, Link2, Sparkles, Gauge, Moon, Mail, type LucideIcon,
} from 'lucide-react'

/** 탭·동작 아이콘(Lucide). 모두 장식이므로 `aria-hidden`이고, 이름은 버튼의 `aria-label`이 맡는다. */
const ICONS = {
  home: House,
  history: History,
  chat: MessageCircle,
  mic: Mic,
  calendar: Calendar,
  ledger: Wallet,
  jobs: Briefcase,
  tokens: ChartColumn,
  games: Gamepad2,
  more: Ellipsis,
  back: ChevronLeft,
  compose: SquarePen,
  folder: Folder,
  plus: Plus,
  close: X,
  split: Columns2,
  chevron: ChevronRight,
  down: ArrowDown,
  send: ArrowUp,
  stop: Square,
  screen: Smartphone,
  globe: Globe,
  clock: Clock,
  bell: Bell,
  gear: Settings,
  wrench: Wrench,
  check: Check,
  alert: TriangleAlert,
  rotate: RotateCw,
  threads: MessagesSquare,
  doc: FileText,
  diff: GitCompare,
  caret: ChevronDown,
  pin: Pin,
  layers: Layers,
  search: Search,
  up: ArrowUpToLine,
  sidebar: PanelLeft,
  report: PanelRight,
  minimize: Minus,
  maximize: Square,
  restore: Copy,
  open: ExternalLink,
  terminal: Terminal,
  sun: Sun,
  link: Link2,
  spark: Sparkles,
  gauge: Gauge,
  moon: Moon,
  mail: Mail,
} satisfies Record<string, LucideIcon>

export type IconName = keyof typeof ICONS

export function Icon({ name, size = 22, strokeWidth = 1.9 }: { name: IconName; size?: number; strokeWidth?: number }) {
  const Glyph = ICONS[name]
  return <Glyph className="icon" size={size} strokeWidth={strokeWidth} aria-hidden="true" />
}
