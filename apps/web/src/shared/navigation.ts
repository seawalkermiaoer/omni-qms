export const objectTypes = [
  'QualityEvent', 'ContainmentAction', 'ProblemSolving', 'RecallCase',
  'ChangeControl', 'ControlledDocument', 'TrainingRecord', 'RiskItem',
  'InspectionSpec', 'AuditCase', 'ComplianceParty', 'ProductReference',
  'LotGenealogy', 'EvidenceSnapshot',
] as const

export const navigation = [
  { label: 'nav.workbench', items: [{ path: '/', label: 'nav.workbench' }] },
  {
    label: 'nav.quality',
    items: [
      { path: '/events', label: 'nav.events' },
      { path: '/objects/ContainmentAction', label: 'objectTypes.ContainmentAction' },
      { path: '/objects/ProblemSolving', label: 'objectTypes.ProblemSolving' },
      { path: '/recalls', label: 'nav.recalls' },
    ],
  },
  {
    label: 'nav.documents',
    items: [
      { path: '/objects/ControlledDocument', label: 'objectTypes.ControlledDocument' },
      { path: '/objects/TrainingRecord', label: 'objectTypes.TrainingRecord' },
      { path: '/objects/ChangeControl', label: 'objectTypes.ChangeControl' },
    ],
  },
  {
    label: 'nav.assurance',
    items: [
      { path: '/objects/AuditCase', label: 'objectTypes.AuditCase' },
      { path: '/objects/RiskItem', label: 'objectTypes.RiskItem' },
      { path: '/objects/InspectionSpec', label: 'objectTypes.InspectionSpec' },
    ],
  },
  {
    label: 'nav.supply',
    items: [
      { path: '/objects/ComplianceParty', label: 'objectTypes.ComplianceParty' },
      { path: '/objects/ProductReference', label: 'objectTypes.ProductReference' },
      { path: '/objects/LotGenealogy', label: 'objectTypes.LotGenealogy' },
    ],
  },
  {
    label: 'nav.system',
    items: [
      { path: '/objects/EvidenceSnapshot', label: 'objectTypes.EvidenceSnapshot' },
      { path: '/system/audit', label: 'nav.audit' },
      { path: '/system/validation', label: 'nav.validation' },
      { path: '/system/sync', label: 'nav.sync' },
      { path: '/system/outbox', label: 'nav.outbox' },
    ],
  },
]
