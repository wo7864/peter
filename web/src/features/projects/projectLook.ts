import {
  BookOpen, Box, Calendar, Camera, ChartColumn, Code, FlaskConical, Folder, Gamepad2, Globe, Heart, Leaf, MessageCircle, Music,
  Pointer, Rocket, Star, Zap, type LucideIcon,
} from 'lucide-react'

/** 프로젝트 아이콘으로 고를 수 있는 모양(Lucide). 키는 저장된 값이라 바꾸지 않는다. */
export const PROJECT_ICONS: Record<string, LucideIcon> = {
  folder: Folder,
  code: Code,
  pointer: Pointer,
  rocket: Rocket,
  bolt: Zap,
  star: Star,
  heart: Heart,
  book: BookOpen,
  flask: FlaskConical,
  cube: Box,
  chart: ChartColumn,
  games: Gamepad2,
  globe: Globe,
  chat: MessageCircle,
  music: Music,
  camera: Camera,
  leaf: Leaf,
  calendar: Calendar,
}

export type ProjectIconName = string

/** 프로젝트 색으로 고를 수 있는 색. */
export const PROJECT_COLORS = ['#ff6b3d', '#f5a524', '#e5484d', '#e93d82', '#a560f0', '#6e7bff', '#2f9bff', '#12b5a6', '#3fbf6b', '#a3a6ad']

export function iconOf(name: string | null): LucideIcon {
  return (name && PROJECT_ICONS[name]) || Folder
}
