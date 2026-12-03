import { Boxes, ChartNoAxesCombined, CreditCard, KeyRound, List, Plug, Route, Users } from '@lucide/vue'

export const sections = [
  {
    title: 'Usage',
    pages: [
      { path: '/', title: 'Overview', icon: ChartNoAxesCombined, admin: false, page: () => import('./pages/Overview.vue') },
      { path: '/requests', title: 'Requests', icon: List, admin: false, page: () => import('./pages/Requests.vue') },
    ],
  },
  {
    title: 'Access',
    pages: [
      { path: '/people', title: 'People', icon: Users, admin: true, page: () => import('./pages/People.vue') },
      { path: '/keys', title: 'Keys', icon: KeyRound, admin: false, page: () => import('./pages/Keys.vue') },
      { path: '/subscriptions', title: 'Subscriptions', icon: CreditCard, admin: false, page: () => import('./pages/Subscriptions.vue') },
    ],
  },
  {
    title: 'Gateway',
    pages: [
      { path: '/providers', title: 'Providers', icon: Plug, admin: true, page: () => import('./pages/Providers.vue') },
      { path: '/models', title: 'Models', icon: Boxes, admin: false, page: () => import('./pages/Models.vue') },
      { path: '/names', title: 'Model names', icon: Route, admin: false, page: () => import('./pages/Names.vue') },
    ],
  },
]
