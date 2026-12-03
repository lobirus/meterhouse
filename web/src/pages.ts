import { Boxes, ChartNoAxesCombined, CreditCard, FileText, History, KeyRound, List, MessagesSquare, Network, Plug, Route, Scale, Settings, Users, Wrench } from '@lucide/vue'
import type { Role } from './api'

const all: Role[] = ['admin', 'viewer', 'manager', 'user']
const wide: Role[] = ['admin', 'viewer']

export const sections = [
  {
    title: 'Usage',
    pages: [
      { path: '/', title: 'Overview', icon: ChartNoAxesCombined, roles: all, page: () => import('./pages/Overview.vue') },
      { path: '/requests', title: 'Requests', icon: List, roles: all, page: () => import('./pages/Requests.vue') },
    ],
  },
  {
    title: 'Access',
    pages: [
      { path: '/people', title: 'People', icon: Users, roles: [...wide, 'manager'] as Role[], page: () => import('./pages/People.vue') },
      { path: '/teams', title: 'Teams', icon: Network, roles: wide, page: () => import('./pages/Teams.vue') },
      { path: '/keys', title: 'Keys', icon: KeyRound, roles: all, page: () => import('./pages/Keys.vue') },
      { path: '/rules', title: 'Rules', icon: Scale, roles: all, page: () => import('./pages/Rules.vue') },
      { path: '/subscriptions', title: 'Subscriptions', icon: CreditCard, roles: all, page: () => import('./pages/Subscriptions.vue') },
    ],
  },
  {
    title: 'Gateway',
    pages: [
      { path: '/providers', title: 'Providers', icon: Plug, roles: wide, page: () => import('./pages/Providers.vue') },
      { path: '/models', title: 'Models', icon: Boxes, roles: all, page: () => import('./pages/Models.vue') },
      { path: '/names', title: 'Model names', icon: Route, roles: all, page: () => import('./pages/Names.vue') },
      { path: '/try', title: 'Try models', icon: MessagesSquare, roles: all, page: () => import('./pages/Try.vue') },
      { path: '/prompts', title: 'Prompts', icon: FileText, roles: all, page: () => import('./pages/Prompts.vue') },
      { path: '/tools', title: 'Tools', icon: Wrench, roles: all, page: () => import('./pages/Tools.vue') },
      { path: '/audit', title: 'Audit log', icon: History, roles: wide, page: () => import('./pages/Audit.vue') },
      { path: '/settings', title: 'Settings', icon: Settings, roles: ['admin'] as Role[], page: () => import('./pages/Settings.vue') },
    ],
  },
]
