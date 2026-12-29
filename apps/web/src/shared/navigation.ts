export const objectTypes = [
  'QualityEvent', 'ContainmentAction', 'ProblemSolving', 'RecallCase',
  'ChangeControl', 'ControlledDocument', 'TrainingRecord', 'RiskItem',
  'InspectionSpec', 'AuditCase', 'ComplianceParty', 'ProductReference',
  'LotGenealogy', 'EvidenceSnapshot',
] as const

export const NAVIGATION_COLLAPSED_KEY = 'qms.navigation.collapsed'
export const NAVIGATION_COLLAPSED_GROUPS_KEY = 'qms.navigation.collapsedGroups'

export const navigation: { label: string; items: { path: string; label: string; icon: string; adminOnly?: boolean }[] }[] = [
  { label: 'nav.workbench', items: [{ path: '/', label: 'nav.workbench', icon: 'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z' }] },
  {
    label: 'nav.quality',
    items: [
      { path: '/events', label: 'nav.events', icon: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18ZM12 7v6m0 3v.5' },
      { path: '/objects/ContainmentAction', label: 'objectTypes.ContainmentAction', icon: 'M12 3 4 6v6c0 5 8 9 8 9s8-4 8-9V6l-8-3ZM8 12h8' },
      { path: '/objects/ProblemSolving', label: 'objectTypes.ProblemSolving', icon: 'm14 6 4 4 3-3a6 6 0 0 1-8 8l-6 6-4-4 6-6a6 6 0 0 1 8-8l-3 3Z' },
      { path: '/recalls', label: 'nav.recalls', icon: 'M3 10a9 9 0 1 1 2 8M3 4v6h6M12 7v5l3 2' },
    ],
  },
  {
    label: 'nav.documents',
    items: [
      { path: '/objects/ControlledDocument', label: 'objectTypes.ControlledDocument', icon: 'M14 2H5v20h14V7l-5-5ZM14 2v6h5M8 12h8M8 16h6' },
      { path: '/objects/TrainingRecord', label: 'objectTypes.TrainingRecord', icon: 'm2 9 10-5 10 5-10 5L2 9ZM6 11v7c4 3 8 3 12 0v-7M22 9v7' },
      { path: '/objects/ChangeControl', label: 'objectTypes.ChangeControl', icon: 'M6 8v8M6 8a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 22a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 8a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 8c0 6-12 2-12 8' },
    ],
  },
  {
    label: 'nav.assurance',
    items: [
      { path: '/objects/AuditCase', label: 'objectTypes.AuditCase', icon: 'M9 4H5v18h14V4h-4M9 2h6v5H9zM8 14l3 3 5-6' },
      { path: '/objects/RiskItem', label: 'objectTypes.RiskItem', icon: 'm12 3 10 18H2L12 3ZM12 9v5m0 3v.5' },
      { path: '/objects/InspectionSpec', label: 'objectTypes.InspectionSpec', icon: 'M9 3h6M10 3v7L4 20a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1l-6-10V3M7 16h10' },
    ],
  },
  {
    label: 'nav.supply',
    items: [
      { path: '/objects/ComplianceParty', label: 'objectTypes.ComplianceParty', icon: 'M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8ZM2 21v-3a6 6 0 0 1 12 0v3M17 3a4 4 0 0 1 0 8m1 3a5 5 0 0 1 4 5v2' },
      { path: '/objects/ProductReference', label: 'objectTypes.ProductReference', icon: 'm12 2 9 5v10l-9 5-9-5V7l9-5ZM3 7l9 5 9-5M12 12v10M7 4.8l9 5' },
      { path: '/objects/LotGenealogy', label: 'objectTypes.LotGenealogy', icon: 'M9 2h6v6H9zM2 16h6v6H2zM16 16h6v6h-6zM12 8v4M5 16v-4h14v4' },
    ],
  },
  {
    label: 'nav.system',
    items: [
      { path: '/objects/EvidenceSnapshot', label: 'objectTypes.EvidenceSnapshot', icon: 'M8 5 10 2h4l2 3h5v16H3V5h5ZM12 9a4 4 0 1 0 0 8 4 4 0 0 0 0-8Z' },
      { path: '/system/audit', label: 'nav.audit', icon: 'm10 13 4-4M8 16l-2 2a4 4 0 0 1-6-6l5-5a4 4 0 0 1 6 0m2 1 2-2a4 4 0 0 1 6 6l-5 5a4 4 0 0 1-6 0' },
      { path: '/system/validation', label: 'nav.validation', icon: 'm12 2 3 2 4 1 1 4 2 3-2 3-1 4-4 1-3 2-3-2-4-1-1-4-2-3 2-3 1-4 4-1 3-2ZM8 12l3 3 5-6' },
      { path: '/system/sync', label: 'nav.sync', icon: 'M3 10a9 9 0 0 1 15-6l3 3M21 2v5h-5M21 14a9 9 0 0 1-15 6l-3-3M3 22v-5h5' },
      { path: '/system/settings', label: 'standalone.settings', icon: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM12 2v3m0 14v3M2 12h3m14 0h3', adminOnly: true },
      { path: '/system/outbox', label: 'nav.outbox', icon: 'm22 2-7 20-4-9-9-4L22 2ZM11 13 22 2' },
    ],
  },
]
