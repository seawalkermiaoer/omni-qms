/**
 * 模拟企业档案：南通瑞康医用高分子有限公司（全部为虚构演示数据）。
 *
 * 产品：一次性使用非PVC多层共挤空输液袋（100/250/500/1000ml），环氧乙烷灭菌，
 * 不含药液；容量检测用水仅为试验介质，不是药品灌装生产。有效期 24 个月。
 * 业务事实分属 ERP/MES/LIMS/WMS/DMS/HR/LMS/OA 八个源系统，QMS 不重建业务主账。
 *
 * 法规基线：docs/feishu/omni-qms/05-最终方案.md 第8节，食品与器械契约必须分开。
 * 《医疗器械生产质量管理规范》2025年第107号公告，2026-11-01施行，
 * 同日废止2014年第64号；已核对商务部转载原文（来源国家药监局）：
 * https://policy.mofcom.gov.cn/claw/clawContent.shtml?id=104034
 * 第45—46条：记录至少覆盖企业规定寿命期且放行后不少于2年，电子备份同等保存。
 * 其他法规/标准引用仅为待复核索引，不据此声称具体条款适用或合规完成。
 * 数值限度取自企业注册产品技术要求（模拟），检验方法与空袋产品适用性待复核。
 *
 * 种子缺口（故意保留）：E1调查未闭环、E1/E7缺连续3批同规格证据；E4仅一次
 * 12cfu/ml复检，不能证明连续14天≤10；E2缺连续5柜次证据。均不得宣称有效或结案。
 * 11/22隔离时未发货，11/24—26仍错误出库是源控制失效负例，11/27召回并迟报，
 * 不回填风险知悉时间掩盖延误。DMS在CC-2026-035仍审查中时生效V4、培训未完成，
 * 是治理缺口而非合规完成。器械召回暂存ERP事实，法定时钟待独立行业契约。
 */

export const COMPANY = {
  tenantCode: 'RK-IVBAG',
  name: '南通瑞康医用高分子有限公司（模拟数据）',
  shortName: '瑞康医用',
  license: {
    production: '苏药监械生产许20190031号（模拟）',
    registration: '国械注准20193140731（模拟）',
    iso13485: 'CN26/31057（模拟，ISO 13485:2016）',
    udiDiPrefix: '0694123450',
  },
  sites: [
    { site_id: 'SITE-NT01', name: '南通高新区碧华路88号（一厂：制袋/热合/灭菌/包装）' },
    { site_id: 'SITE-NT02', name: '南通苏锡通园区江山路12号（二厂：组合盖注塑与组装）' },
  ],
  people: {
    qa: { name: '沈静', title: 'QA经理 / 产品放行负责人', email: 'qa@example.test' },
    director: { name: '顾建华', title: '质量总监 / 管理者代表', email: 'director@example.test' },
    operator: { name: '陆明', title: '制袋与热合车间操作员', email: 'operator@example.test' },
  },
}

/** 源系统与其真实承担的主账。 */
export const SOURCE_SYSTEMS = [
  {
    system: 'ERP',
    product: '用友 U9 cloud',
    dataset: '采购订单、供应商主数据、物料主账、销售发货单',
    business_owner: '供应链部 周敏',
    interface_owner: '信息部 赵磊',
    risk_level: 'HIGH',
    token: 'B',
  },
  {
    system: 'MES',
    product: '制袋与热合执行系统（批记录/工艺参数/灭菌柜次）',
    dataset: '批生产记录、热合工艺与袋体容量校准、在线检漏剔除、灭菌柜次',
    business_owner: '生产部 何军',
    interface_owner: '信息部 赵磊',
    risk_level: 'CRITICAL',
    token: 'A',
  },
  {
    system: 'LIMS',
    product: 'LabWare LIMS',
    dataset: '原辅料/中间品/成品检验、纯化水监测、EO残留、无菌与内毒素',
    business_owner: 'QC实验室 吴倩',
    interface_owner: '信息部 赵磊',
    risk_level: 'CRITICAL',
    token: 'A',
  },
  {
    system: 'WMS',
    product: '富勒 FLUX WMS',
    dataset: '批号库存、库位、冻结/放行状态、出库发运',
    business_owner: '仓储部 孙浩',
    interface_owner: '信息部 赵磊',
    risk_level: 'HIGH',
    token: 'A',
  },
  {
    system: 'DMS',
    product: '文档管理系统（SOP/工艺规程/验证文件）',
    dataset: '受控文件版本、生效与废止、修订记录',
    business_owner: 'QA 沈静',
    interface_owner: '信息部 赵磊',
    risk_level: 'HIGH',
    token: 'B',
  },
  {
    system: 'HR',
    product: '人力资源系统',
    dataset: '人员、岗位、上岗资质与健康证明',
    business_owner: '人事部 林芳',
    interface_owner: '信息部 赵磊',
    risk_level: 'MEDIUM',
    token: 'B',
  },
  {
    system: 'LMS',
    product: '培训管理系统',
    dataset: '培训计划、签到、考核与上岗授权',
    business_owner: '人事部 林芳',
    interface_owner: '信息部 赵磊',
    risk_level: 'MEDIUM',
    token: 'B',
  },
  {
    system: 'OA',
    product: '泛微 OA',
    dataset: '日/周/月履职检查、审批流、监管报告任务',
    business_owner: '总经办 郑凯',
    interface_owner: '信息部 赵磊',
    risk_level: 'MEDIUM',
    token: 'B',
  },
]

/** 成品与自制半成品。注册证号、UDI-DI 均为模拟。 */
export const PRODUCTS = [
  { product_ref: 'IVB-100', name: '一次性使用非PVC多层共挤输液袋 100ml', spec: '100ml', udi_di: '06941234500017', shelf_life_months: 24 },
  { product_ref: 'IVB-250', name: '一次性使用非PVC多层共挤输液袋 250ml', spec: '250ml', udi_di: '06941234500024', shelf_life_months: 24 },
  { product_ref: 'IVB-500', name: '一次性使用非PVC多层共挤输液袋 500ml', spec: '500ml', udi_di: '06941234500031', shelf_life_months: 24 },
  { product_ref: 'IVB-1000', name: '一次性使用非PVC多层共挤输液袋 1000ml', spec: '1000ml', udi_di: '06941234500048', shelf_life_months: 24 },
  { product_ref: 'CAP-ASSY', name: '输液袋组合盖（加药口+输液口+卤化丁基胶塞）', spec: '自制半成品', udi_di: null, shelf_life_months: 12 },
]

/** 原辅料与包材，供应商全部虚构。 */
export const MATERIALS = [
  { material_ref: 'MAT-FILM-3L', name: '三层共挤输液用膜 0.35mm', supplier: '苏州华瑞医用膜材有限公司', unit: 'kg', spec: '厚度 0.35±0.03mm，内层PP共聚物/中层PP/外层PP' },
  { material_ref: 'MAT-STOPPER', name: '注射用卤化丁基橡胶塞', supplier: '宁波康泰医用橡胶制品有限公司', unit: '只', spec: '配方FM-2，穿刺力≤10N，自密性合格' },
  { material_ref: 'MAT-PORT', name: '医用聚丙烯接口（加药口/输液口）', supplier: '常州精塑医用接口有限公司', unit: '只', spec: 'PP医用级，圆锥接头符合GB/T 1962.1' },
  { material_ref: 'MAT-POUCH', name: '医用透析纸/PE复合外包装袋', supplier: '上海洁诺医用包装有限公司', unit: '只', spec: 'YY/T 0698.5-2009 透气材料与塑料膜可密封组合袋，阻菌性合格' },
  { material_ref: 'MAT-LABEL', name: '标签与说明书 V3.0', supplier: '南通瑞康印务有限公司', unit: '套', spec: '含UDI、注册证号、灭菌方式与有效期' },
  { material_ref: 'MAT-EO', name: '环氧乙烷灭菌剂', supplier: '南通华润气体有限公司', unit: 'kg', spec: '纯度≥99.9%，符合GB/T 16886.7残留控制要求' },
]

export const SUPPLIERS = [
  { party_name: '苏州华瑞医用膜材有限公司', party_type: 'SUPPLIER', scope: '三层共挤输液用膜', audit: '2026-08-12 现场审计，结论：合格（2项一般缺陷已关闭）', license: '营业执照91320500MA1XXXXX0K（模拟）' },
  { party_name: '宁波康泰医用橡胶制品有限公司', party_type: 'SUPPLIER', scope: '卤化丁基橡胶塞', audit: '2026-07-03 现场审计，结论：合格', license: '药包材登记号B20190001234（模拟）' },
  { party_name: '常州精塑医用接口有限公司', party_type: 'SUPPLIER', scope: '医用聚丙烯接口、组合盖外盖', audit: '2026-09-18 书面审计，结论：合格', license: '营业执照91320400MA1XXXXX2P（模拟）' },
  { party_name: '上海洁诺医用包装有限公司', party_type: 'SUPPLIER', scope: '透析纸/PE复合外袋', audit: '2026-06-22 现场审计，结论：合格', license: '营业执照91310000MA1XXXXX7T（模拟）' },
  { party_name: '南通华润气体有限公司', party_type: 'SUPPLIER', scope: '环氧乙烷灭菌剂', audit: '2026-05-14 资质审计，结论：合格', license: '危化品经营许可证（模拟）' },
  { party_name: '安徽恒瑞医用膜材有限公司', party_type: 'SUPPLIER', scope: '三层共挤输液用膜（第二供方，变更CC-2026-031新增）', audit: '2026-11-26 现场审计，结论：合格（待变更生效）', license: '营业执照91340100MA2XXXXX3R（模拟）' },
]

export const CUSTOMERS = [
  { party_name: '江海医药商业有限公司', party_type: 'CUSTOMER', scope: '江苏省内配送，收货仓库：南通市崇川区' },
  { party_name: '通城医疗器械销售有限公司', party_type: 'CUSTOMER', scope: '二级经销，覆盖盐城/泰州' },
  { party_name: '康宁医疗供应链（苏州）有限公司', party_type: 'CUSTOMER', scope: '苏州市区医院配送' },
  { party_name: '南通市江海医院（模拟）', party_type: 'USER', scope: '医疗机构使用单位，静脉用药调配中心' },
  { party_name: '泰州市仁济医院（模拟）', party_type: 'USER', scope: '医疗机构使用单位，输液室' },
]

/**
 * 批号规则：成品 IVB-YYMMDD-流水；灭菌柜次 EO-YYMMDD-柜次；
 * 原料批沿用供应商批号；包装批 PK-YYMMDD-流水。
 * RAW occurred_at 为到货，成品批 occurred_at 为制袋批完成时间（不代表已灭菌/已放行），
 * started_at 为跨日生产开始时间；灭菌柜次 occurred_at 为进入灭菌时间。
 */
export const LOTS = [
  { lot_ref: 'FM-260902-03', product_ref: 'MAT-FILM-3L', kind: 'RAW', site_id: 'SITE-NT01', quantity: 1250, unit: 'kg', occurred_at: '2026-09-05T01:20:00Z', supplier_lot: 'HR260902-03', material: 'MAT-FILM-3L' },
  { lot_ref: 'RS-260825-01', product_ref: 'MAT-STOPPER', kind: 'RAW', site_id: 'SITE-NT02', quantity: 250000, unit: '只', occurred_at: '2026-09-02T02:10:00Z', supplier_lot: 'KT260825-01', material: 'MAT-STOPPER' },
  { lot_ref: 'PT-260901-02', product_ref: 'MAT-PORT', kind: 'RAW', site_id: 'SITE-NT02', quantity: 250000, unit: '只', occurred_at: '2026-09-04T06:30:00Z', supplier_lot: 'JS260901-02', material: 'MAT-PORT' },
  { lot_ref: 'PK-260905-01', product_ref: 'MAT-POUCH', kind: 'RAW', site_id: 'SITE-NT01', quantity: 120000, unit: '只', occurred_at: '2026-09-06T02:00:00Z', supplier_lot: 'JN260905-01', material: 'MAT-POUCH' },
  { lot_ref: 'CAP-260908-01', product_ref: 'CAP-ASSY', kind: 'INTERMEDIATE', site_id: 'SITE-NT02', quantity: 102600, unit: '套', occurred_at: '2026-09-08T06:00:00Z', material: 'CAP-ASSY' },
  { lot_ref: 'FM-261028-01', product_ref: 'MAT-FILM-3L', kind: 'RAW', site_id: 'SITE-NT01', quantity: 2600, unit: 'kg', occurred_at: '2026-11-02T01:40:00Z', supplier_lot: 'HR261028-01', material: 'MAT-FILM-3L' },
  { lot_ref: 'FM-261105-02', product_ref: 'MAT-FILM-3L', kind: 'RAW', site_id: 'SITE-NT01', quantity: 780, unit: 'kg', occurred_at: '2026-11-07T03:05:00Z', supplier_lot: 'HR261105-02', material: 'MAT-FILM-3L', iqc: 'REJECTED', iqc_reason: '厚度实测0.318mm，低于0.35±0.03mm下限' },

  { lot_ref: 'IVB-260915-01', product_ref: 'IVB-250', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 24600, unit: '袋', occurred_at: '2026-09-15T08:00:00Z', expiry: '2028-09-14', udi: '(01)06941234500024(10)IVB26091501(11)260915(17)280914' },
  { lot_ref: 'IVB-261020-01', product_ref: 'IVB-500', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 12000, unit: '袋', occurred_at: '2026-10-20T08:20:00Z', expiry: '2028-10-19', udi: '(01)06941234500031(10)IVB26102001(11)261020(17)281019' },
  { lot_ref: 'IVB-261108-02', product_ref: 'IVB-500', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 12000, unit: '袋', occurred_at: '2026-11-08T07:45:00Z', expiry: '2028-11-07', udi: '(01)06941234500031(10)IVB26110802(11)261108(17)281107', hold: '可见异物不合格，全批冻结' },
  { lot_ref: 'IVB-261120-03', product_ref: 'IVB-250', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 18000, unit: '袋', started_at: '2026-11-18T00:00:00+08:00', occurred_at: '2026-11-20T09:10:00Z', expiry: '2028-11-19', udi: '(01)06941234500024(10)IVB26112003(11)261120(17)281119', hold: 'EO残留超标，已发货部分启动二级召回' },
  { lot_ref: 'IVB-261125-01', product_ref: 'IVB-100', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 30000, unit: '袋', occurred_at: '2026-11-25T08:05:00Z', expiry: '2028-11-24', udi: '(01)06941234500017(10)IVB26112501(11)261125(17)281124', hold: '在线检漏剔除3袋，批评估中' },
  { lot_ref: 'IVB-261203-01', product_ref: 'IVB-1000', kind: 'FINISHED', site_id: 'SITE-NT01', quantity: 6000, unit: '袋', occurred_at: '2026-12-03T08:30:00Z', expiry: '2028-12-02', udi: '(01)06941234500048(10)IVB26120301(11)261203(17)281202', hold: '待无菌培养完成和批记录审核，未放行' },

  { lot_ref: 'EO-260916-01', product_ref: 'IVB-250', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 24600, unit: '袋', occurred_at: '2026-09-16T02:00:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 24, aeration_temperature_c: 50 } },
  { lot_ref: 'EO-261021-02', product_ref: 'IVB-500', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 12000, unit: '袋', occurred_at: '2026-10-21T02:30:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 24, aeration_temperature_c: 50 } },
  { lot_ref: 'EO-261109-01', product_ref: 'IVB-500', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 12000, unit: '袋', occurred_at: '2026-11-09T02:10:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 24, aeration_temperature_c: 50 } },
  { lot_ref: 'EO-261120-01', product_ref: 'IVB-250', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 18000, unit: '袋', occurred_at: '2026-11-20T10:00:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 12, aeration_temperature_c: 43, deviation: '解析时间12h（工艺要求≥24h），解析房温度43℃（工艺要求50±5℃）' } },
  { lot_ref: 'EO-261126-02', product_ref: 'IVB-100', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 30000, unit: '袋', occurred_at: '2026-11-26T02:40:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 24, aeration_temperature_c: 50 } },
  { lot_ref: 'EO-261204-01', product_ref: 'IVB-1000', kind: 'STERILIZATION', site_id: 'SITE-NT01', quantity: 6000, unit: '袋', occurred_at: '2026-12-04T02:20:00Z', cycle: { temperature_c: 55, humidity_pct: 60, eo_concentration_mg_l: 600, exposure_hours: 4, aeration_hours: 24, aeration_temperature_c: 50 } },
]

/**
 * 追溯图谱（平台 /genealogy 接口口径）。
 * 平台只接受质量/体积单位（mg,g,kg,t,mL,L,m3），因此组件按 BOM 单重折算为 kg：
 * 胶塞 2g/只、接口 3g/只、组合盖 8g/套、透析纸/PE外袋 5g/只。
 * 灭菌柜次不是物料批，作为 MES 工艺事实留存（见 STERILIZATION_CYCLES），不进谱系边。
 */
export const GENEALOGY_LOTS = [
  { lot_key: 'WMS-FM-260902-03', lot_ref: 'FM-260902-03', lot_kind: 'RAW', site_id: 'SITE-NT01', source_system: 'WMS', material_ref: 'MAT-FILM-3L', material_version: '1', supplier_lot_ref: 'HR260902-03' },
  { lot_key: 'WMS-FM-261028-01', lot_ref: 'FM-261028-01', lot_kind: 'RAW', site_id: 'SITE-NT01', source_system: 'WMS', material_ref: 'MAT-FILM-3L', material_version: '1', supplier_lot_ref: 'HR261028-01' },
  { lot_key: 'WMS-FM-261105-02', lot_ref: 'FM-261105-02', lot_kind: 'RAW', site_id: 'SITE-NT01', source_system: 'WMS', material_ref: 'MAT-FILM-3L', material_version: '1', supplier_lot_ref: 'HR261105-02' },
  { lot_key: 'WMS-RS-260825-01', lot_ref: 'RS-260825-01', lot_kind: 'RAW', site_id: 'SITE-NT02', source_system: 'WMS', material_ref: 'MAT-STOPPER', material_version: '1', supplier_lot_ref: 'KT260825-01' },
  { lot_key: 'WMS-PT-260901-02', lot_ref: 'PT-260901-02', lot_kind: 'RAW', site_id: 'SITE-NT02', source_system: 'WMS', material_ref: 'MAT-PORT', material_version: '1', supplier_lot_ref: 'JS260901-02' },
  { lot_key: 'WMS-PK-260905-01', lot_ref: 'PK-260905-01', lot_kind: 'RAW', site_id: 'SITE-NT01', source_system: 'WMS', material_ref: 'MAT-POUCH', material_version: '1', supplier_lot_ref: 'JN260905-01' },
  { lot_key: 'MES-CAP-260908-01', lot_ref: 'CAP-260908-01', lot_kind: 'INTERMEDIATE', site_id: 'SITE-NT02', source_system: 'MES', material_ref: 'CAP-ASSY', material_version: '1' },
  { lot_key: 'MES-IVB-260915-01', lot_ref: 'IVB-260915-01', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-250', material_version: '1', expiry_at: '2028-09-14T00:00:00+08:00' },
  { lot_key: 'MES-IVB-261020-01', lot_ref: 'IVB-261020-01', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-500', material_version: '1', expiry_at: '2028-10-19T00:00:00+08:00' },
  { lot_key: 'MES-IVB-261108-02', lot_ref: 'IVB-261108-02', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-500', material_version: '1', expiry_at: '2028-11-07T00:00:00+08:00' },
  { lot_key: 'MES-IVB-261120-03', lot_ref: 'IVB-261120-03', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-250', material_version: '1', expiry_at: '2028-11-19T00:00:00+08:00' },
  { lot_key: 'MES-IVB-261125-01', lot_ref: 'IVB-261125-01', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-100', material_version: '1', expiry_at: '2028-11-24T00:00:00+08:00' },
  { lot_key: 'MES-IVB-261203-01', lot_ref: 'IVB-261203-01', lot_kind: 'FINISHED', site_id: 'SITE-NT01', source_system: 'MES', material_ref: 'IVB-1000', material_version: '1', expiry_at: '2028-12-02T00:00:00+08:00' },
]

/** 每批成品投料：膜材、已组装组合盖、外袋（kg）；胶塞/接口只在组合盖组装时消耗。 */
const BOM = {
  'IVB-260915-01': { film: 'FM-260902-03', film_kg: 620, cap_kg: 196.8, pouch_kg: 123, at: '2026-09-15' },
  'IVB-261020-01': { film: 'FM-260902-03', film_kg: 480, cap_kg: 96, pouch_kg: 60, at: '2026-10-20' },
  'IVB-261108-02': { film: 'FM-261028-01', film_kg: 420, cap_kg: 96, pouch_kg: 60, at: '2026-11-08' },
  'IVB-261120-03': { film: 'FM-261028-01', film_kg: 450, cap_kg: 144, pouch_kg: 90, at: '2026-11-18' },
  'IVB-261125-01': { film: 'FM-261028-01', film_kg: 300, cap_kg: 240, pouch_kg: 150, at: '2026-11-25' },
  'IVB-261203-01': { film: 'FM-261028-01', film_kg: 360, cap_kg: 48, pouch_kg: 30, at: '2026-12-03' },
}

export const GENEALOGY_EDGES = Object.entries(BOM).flatMap(([lot, bom]) => {
  const to = { to_site_id: 'SITE-NT01', to_source_system: 'MES', to_lot_key: `MES-${lot}` }
  const edge = (fromKey, fromSite, fromSystem, kg, hour) => ({
    from_site_id: fromSite,
    from_source_system: fromSystem,
    from_lot_key: fromKey,
    ...to,
    edge_kind: 'CONSUMPTION',
    quantity: kg,
    unit: 'kg',
    occurred_at: `${bom.at}T0${hour}:00:00+08:00`,
    source_system: fromSystem,
  })
  return [
    edge(`WMS-${bom.film}`, 'SITE-NT01', 'WMS', bom.film_kg, 1),
    edge('MES-CAP-260908-01', 'SITE-NT02', 'MES', bom.cap_kg, 4),
    edge('WMS-PK-260905-01', 'SITE-NT01', 'WMS', bom.pouch_kg, 5),
  ]
})

/** 组合盖半成品批由胶塞与接口组装（二厂）。 */
// 组合盖 8g/套 = 胶塞 2g/只 × 1只 + 接口 3g/只 × 2只；102600 套 → 胶塞 205.2kg、接口 615.6kg，
// 与下游六批成品领用的 820.8kg 组合盖守恒。
export const GENEALOGY_COMPONENT_EDGES = [
  { from_site_id: 'SITE-NT02', from_source_system: 'WMS', from_lot_key: 'WMS-RS-260825-01', to_site_id: 'SITE-NT02', to_source_system: 'MES', to_lot_key: 'MES-CAP-260908-01', edge_kind: 'CONSUMPTION', quantity: 205.2, unit: 'kg', occurred_at: '2026-09-08T02:00:00+08:00', source_system: 'WMS' },
  { from_site_id: 'SITE-NT02', from_source_system: 'WMS', from_lot_key: 'WMS-PT-260901-02', to_site_id: 'SITE-NT02', to_source_system: 'MES', to_lot_key: 'MES-CAP-260908-01', edge_kind: 'CONSUMPTION', quantity: 615.6, unit: 'kg', occurred_at: '2026-09-08T03:00:00+08:00', source_system: 'WMS' },
]

/** 灭菌柜次（MES 工艺事实，非物料批）。 */
export const STERILIZATION_CYCLES = LOTS.filter((lot) => lot.kind === 'STERILIZATION')

/** 发货事实（ERP/WMS），召回数量必须与之守恒。 */
export const SHIPMENTS = [
  { lot_ref: 'IVB-260915-01', customer: '江海医药商业有限公司', quantity: 12000, unit: '袋', occurred_at: '2026-09-20T02:00:00Z', order: 'SO-260918-0117' },
  { lot_ref: 'IVB-260915-01', customer: '通城医疗器械销售有限公司', quantity: 12000, unit: '袋', occurred_at: '2026-09-22T03:10:00Z', order: 'SO-260920-0126' },
  { lot_ref: 'IVB-261020-01', customer: '康宁医疗供应链（苏州）有限公司', quantity: 6000, unit: '袋', occurred_at: '2026-10-26T02:40:00Z', order: 'SO-261024-0203' },
  { lot_ref: 'IVB-261020-01', customer: '南通市江海医院（模拟）', quantity: 5400, unit: '袋', occurred_at: '2026-10-28T06:20:00Z', order: 'SO-261026-0211' },
  { lot_ref: 'IVB-261120-03', customer: '江海医药商业有限公司', quantity: 6000, unit: '袋', occurred_at: '2026-11-24T02:20:00Z', order: 'SO-261122-0308' },
  { lot_ref: 'IVB-261120-03', customer: '通城医疗器械销售有限公司', quantity: 3600, unit: '袋', occurred_at: '2026-11-25T03:00:00Z', order: 'SO-261123-0312' },
  { lot_ref: 'IVB-261120-03', customer: '泰州市仁济医院（模拟）', quantity: 2400, unit: '袋', occurred_at: '2026-11-26T07:10:00Z', order: 'SO-261125-0319' },
]

/** LIMS 检验事实。限度取自企业注册产品技术要求 PTR-IVB-2019（模拟）。 */
export const INSPECTIONS = [
  { id: 'LIMS-IQC-260905-01', lot_ref: 'FM-260902-03', test_code: 'THICKNESS', name: '膜材厚度', method: 'GB/T 6672-2001', spec_version: 'PTR-IVB-2019', value: 0.352, limit: '0.35±0.03mm', unit: 'mm', status: 'NORMAL', occurred_at: '2026-09-05T03:20:00Z' },
  { id: 'LIMS-IQC-261107-02', lot_ref: 'FM-261105-02', test_code: 'THICKNESS', name: '膜材厚度', method: 'GB/T 6672-2001', spec_version: 'PTR-IVB-2019', value: 0.318, limit: '0.35±0.03mm', unit: 'mm', status: 'ABNORMAL', occurred_at: '2026-11-07T05:40:00Z' },
  { id: 'LIMS-FP-260918-01', lot_ref: 'IVB-260915-01', test_code: 'EO-RESIDUE', name: '环氧乙烷残留', method: 'GB/T 14233.1-2022 气相色谱法', spec_version: 'PTR-IVB-2019', value: 2.1, limit: '≤10µg/g', unit: 'ug_per_g', status: 'NORMAL', occurred_at: '2026-09-18T06:00:00Z' },
  { id: 'LIMS-FP-261110-03', lot_ref: 'IVB-261108-02', test_code: 'VISIBLE-PARTICLE', name: '可见异物（灯检）', method: '中国药典2025年版四部通则0904', spec_version: 'PTR-IVB-2019', value: 7, limit: '不得检出', unit: '袋/2000袋抽样', status: 'ABNORMAL', occurred_at: '2026-11-10T07:30:00Z', detail: '2000袋抽样中7袋可见白色纤维状异物，长度约1.5mm' },
  { id: 'LIMS-FP-261110-04', lot_ref: 'IVB-261108-02', test_code: 'SUBVISIBLE-PARTICLE', name: '不溶性微粒', method: '中国药典2025年版四部通则0903', spec_version: 'PTR-IVB-2019', value: 32, limit: '≥10µm ≤25粒/ml', unit: 'particle_per_ml', status: 'ABNORMAL', occurred_at: '2026-11-10T08:10:00Z' },
  { id: 'LIMS-FP-261116-05', lot_ref: 'IVB-261108-02', test_code: 'VISIBLE-PARTICLE', name: '可见异物（100%灯检筛选后复查）', method: '中国药典2025年版四部通则0904（空袋浸提方法适用性待复核）', spec_version: 'PTR-IVB-2019', value: 0, limit: '不得检出', unit: '袋/11981袋全检', status: 'NORMAL', occurred_at: '2026-11-16T08:00:00Z', retest_of: 'LIMS-FP-261110-03', retest_reason: '隔离状态下全批灯检筛出19袋（含原抽样7袋），其余11981袋复查未见纤维；仅为同批筛选结果，不替代初检不合格与调查', approved_by: '顾建华（质量总监）', detail: '沿用源记录RW-261113-01，19袋分区隔离待处置；全批仍冻结，未获返工放行批准' },
  { id: 'LIMS-FP-261116-06', lot_ref: 'IVB-261108-02', test_code: 'SUBVISIBLE-PARTICLE', name: '不溶性微粒（调查性复检）', method: '中国药典2025年版四部通则0903（空袋浸提方法适用性待复核）', spec_version: 'PTR-IVB-2019', value: 11, limit: '≥10µm ≤25粒/ml', unit: 'particle_per_ml', status: 'NORMAL', occurred_at: '2026-11-16T09:20:00Z', retest_of: 'LIMS-FP-261110-04', retest_reason: '同批隔离样品调查性复检：≥10µm为11粒/ml、≥25µm为1粒/ml；取样代表性与初复检差异尚待调查，不能据此证明污染已消除或CAPA有效，成品未换膜', approved_by: '顾建华（质量总监）' },
  { id: 'LIMS-FP-261119-01', lot_ref: 'IVB-261120-03', test_code: 'FILL-VOLUME', name: '袋体容量校准（称量法）', method: 'PTR-IVB-2019 附录A 空袋注水称量法', spec_version: 'PTR-IVB-2019', value: 242, limit: '250ml±3%', unit: 'ml', status: 'ABNORMAL', occurred_at: '2026-11-19T06:30:00Z', detail: '在制空袋抽检10袋，试验注水称量折算袋体容量均值242ml，低于标称容量250ml的下限242.5ml；热合模具有效容积偏差，不是药液装量' },
  { id: 'LIMS-FP-261122-01', lot_ref: 'IVB-261120-03', test_code: 'EO-RESIDUE', name: '环氧乙烷残留', method: 'GB/T 14233.1-2022 气相色谱法', spec_version: 'PTR-IVB-2019', value: 14.6, limit: '≤10µg/g', unit: 'ug_per_g', status: 'ABNORMAL', occurred_at: '2026-11-22T06:20:00Z', detail: '柜次EO-261120-01解析不足，残留14.6µg/g' },
  { id: 'LIMS-FP-261128-02', lot_ref: 'IVB-261120-03', test_code: 'EO-RESIDUE', name: '环氧乙烷残留（复检）', method: 'GB/T 14233.1-2022 气相色谱法', spec_version: 'PTR-IVB-2019', value: 3.4, limit: '≤10µg/g', unit: 'ug_per_g', status: 'NORMAL', occurred_at: '2026-11-28T06:00:00Z', retest_of: 'LIMS-FP-261122-01', retest_reason: '更换疏水阀后补充解析24h（50±5℃连续记录），按GB/T 14233.1-2022复检合格；该批仍因召回程序未结案', approved_by: '顾建华（质量总监）', detail: '补充解析24h后复检合格' },
  { id: 'LIMS-FP-261127-01', lot_ref: 'IVB-261125-01', test_code: 'SEAL-INTEGRITY', name: '密封完整性（染色液穿透法）', method: 'YY/T 0681.4-2021', spec_version: 'PTR-IVB-2019', value: 3, limit: '0袋渗漏', unit: '袋/30000袋', status: 'ABNORMAL', occurred_at: '2026-11-27T05:20:00Z', detail: '在线检漏剔除3袋热合边渗漏，位置集中在加药口侧' },
  { id: 'LIMS-WATER-261112-01', lot_ref: 'PW-261112', test_code: 'MICRO-LIMIT', name: '纯化水微生物限度', method: '中国药典2025年版四部通则1105', spec_version: 'PW-SPEC-2026', value: 120, limit: '≤100cfu/ml', unit: 'cfu_per_ml', status: 'ABNORMAL', occurred_at: '2026-11-12T02:40:00Z', detail: '制袋车间清洁用水点PW-03取样' },
  { id: 'LIMS-WATER-261115-02', lot_ref: 'PW-261115', test_code: 'MICRO-LIMIT', name: '纯化水微生物限度（消毒后复检）', method: '中国药典2025年版四部通则1105', spec_version: 'PW-SPEC-2026', value: 12, limit: '≤100cfu/ml', unit: 'cfu_per_ml', status: 'NORMAL', occurred_at: '2026-11-15T02:40:00Z', retest_of: 'LIMS-WATER-261112-01', retest_reason: 'PW-03支管切除死角并完成巴氏消毒（回水≥65℃保持2h）后，同一取样点复检12cfu/ml', approved_by: '顾建华（质量总监）' },
  { id: 'LIMS-FP-261201-01', lot_ref: 'IVB-261125-01', test_code: 'ENDOTOXIN', name: '细菌内毒素', method: '中国药典2025年版四部通则1143 凝胶法', spec_version: 'PTR-IVB-2019', value: 0.31, limit: '≤0.25EU/ml', unit: 'eu_per_ml', status: 'ABNORMAL', occurred_at: '2026-12-01T06:40:00Z' },
  { id: 'LIMS-FP-261205-01', lot_ref: 'IVB-261203-01', test_code: 'EO-RESIDUE', name: '环氧乙烷残留', method: 'GB/T 14233.1-2022 气相色谱法', spec_version: 'PTR-IVB-2019', value: 1.8, limit: '≤10µg/g', unit: 'ug_per_g', status: 'NORMAL', occurred_at: '2026-12-05T06:40:00Z' },
  { id: 'LIMS-FP-261205-02', lot_ref: 'IVB-261203-01', test_code: 'STERILITY', name: '无菌检查（培养中，非最终结论）', method: '中国药典2025年版四部通则1101 薄膜过滤法（空袋适用性待复核）', spec_version: 'PTR-IVB-2019', value: null, limit: '无菌生长', unit: 'cfu', status: 'PENDING', occurred_at: '2026-12-05T07:00:00Z', detail: '12月5日开始培养，培养周期尚未结束；尚未形成最终检验结论，批次不得据此放行' },
  { id: 'LIMS-FP-261205-03', lot_ref: 'IVB-261203-01', test_code: 'FILL-VOLUME', name: '袋体容量校准（1000ml空袋）', method: 'PTR-IVB-2019 附录A 空袋注水称量法', spec_version: 'PTR-IVB-2019', value: 1002, limit: '1000ml±3%', unit: 'ml', status: 'NORMAL', occurred_at: '2026-12-05T07:30:00Z' },
]

/** MES 工艺与在线检漏事实。 */
export const MES_FACTS = [
  { id: 'MES-SEAL-261125-01', lot_ref: 'IVB-261125-01', kind: 'SEAL-PARAMETER', occurred_at: '2026-11-25T07:20:00Z', payload: { sealing_temperature_c: 166, spec: '175±5℃', sealing_pressure_mpa: 0.42, dwell_seconds: 1.8, station: '热合工位ST-04', shift: '甲班', operator: '陆明' }, abnormal: true, detail: '热合温度166℃低于工艺下限170℃' },
  { id: 'MES-LEAK-261125-02', lot_ref: 'IVB-261125-01', kind: 'INLINE-LEAK-REJECT', occurred_at: '2026-11-25T09:40:00Z', payload: { rejected_count: 3, inspected_count: 30000, reject_station: '在线检漏LT-02', defect: '热合边渗漏', lot_ref: 'IVB-261125-01' }, abnormal: true },
  // MES-FILL / FILL-VOLUME 为历史接口标识，保留供脚本引用，业务含义为袋体容量校准。
  { id: 'MES-FILL-261118-01', lot_ref: 'IVB-261120-03', kind: 'FILL-VOLUME', occurred_at: '2026-11-18T08:15:00Z', payload: { target_ml: 250, measured_ml: 242, deviation_pct: -3.2, mold: '制袋热合模具MD-02', test_medium: '检验用水（仅用于空袋容量校准）', batch: 'IVB-261120-03' }, abnormal: true, detail: '袋体容量校准不合格：实测242ml，低于标称250ml下限242.5ml，热合模具有效容积偏差' },
  { id: 'MES-SEAL-261203-01', lot_ref: 'IVB-261203-01', kind: 'SEAL-PARAMETER', occurred_at: '2026-12-03T07:10:00Z', payload: { sealing_temperature_c: 176, spec: '175±5℃', sealing_pressure_mpa: 0.45, dwell_seconds: 2.0, station: '热合工位ST-01', shift: '乙班', operator: '陆明' }, abnormal: false },
  { id: 'MES-ENV-261205-01', lot_ref: 'ENV-261205', kind: 'CLEANROOM-ENV', occurred_at: '2026-12-05T01:00:00Z', payload: { room: '制袋间C+A', temperature_c: 22.4, humidity_pct: 48, pressure_diff_pa: 12.5, particle_05um: 1240, particle_5um: 8, class: 'C级背景下的A级', limit_particle_5um: 29 }, abnormal: false },
]

/** 质量事件：如实停在CAPA进行中、调查或围堵阶段；不以单次复检或异规格结果伪造闭环。 */
export const EVENTS = [
  {
    key: 'E1',
    title: '批IVB-261108-02可见异物与不溶性微粒不合格',
    description: 'LIMS成品检验：2000袋抽样中7袋可见白色纤维状异物；不溶性微粒≥10µm为32粒/ml，超出PTR-IVB-2019限值25粒/ml。该批12000袋尚未发货，已全批冻结。制袋环境污染调查未闭环；同批筛选与调查性复检不能替代初检，缺连续3批同规格500ml成品的有效性证据。',
    severity: 'CRITICAL',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-FP-261110-03',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    target_state: 'CAPA_IN_PROGRESS',
    hold: { reason: 'PROCESS_DEVIATION', system: 'WMS', target: 'IVB-261108-02', quantity: 12000 },
    capa: {
      title: 'CAPA-2026-041 制袋环境纤维污染调查与预防',
      root_cause: '制袋环境纤维污染假设：回风口过滤材料破损可能带入纤维，尚缺异物材质鉴别、环境与样品比对证据；膜材及取样污染等来源仍待排查，根因尚未确认。',
      criteria: '连续3批同规格500ml成品可见异物0袋检出、不溶性微粒≥10µm≤25粒/ml，且制袋间悬浮粒子≥5µm≤29粒/m³；先完成根因调查与方法适用性确认',
      metric: 'visible_particle_reject_count',
      observation_days: 30,
      action: '隔离全批并保留原不合格样品，开展纤维鉴别与环境比对；检查更换回风口过滤材料并验证清洁效果；修订SOP-PR-010清洁检查条款。成品不得通过换膜作为返工，筛选不等于获准放行。',
    },
  },
  {
    key: 'E2',
    title: '柜次EO-261120-01环氧乙烷残留14.6µg/g超标',
    description: '11月22日LIMS检出EO残留14.6µg/g（限值10µg/g），批IVB-261120-03共18000袋隔离时仍未发货。11月24—26日ERP/WMS仍错误出库12000袋至3家经营/使用单位，是源控制失效负例，不是合规放行；11月27日才启动二级召回并报告，保留11月22日知悉风险时间与迟报缺口。剩余6000袋冻结；缺连续5柜次有效性证据。',
    severity: 'CRITICAL',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-FP-261122-01',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    target_state: 'CAPA_IN_PROGRESS',
    hold: { reason: 'CHEMICAL', system: 'WMS', target: 'IVB-261120-03', quantity: 6000 },
    capa: {
      title: 'CAPA-2026-045 EO解析工艺偏离',
      root_cause: '解析房蒸汽疏水阀故障，温度降至43℃（工艺50±5℃）；当时有效的SOP-ST-005 V3.0已要求解析≥24h，实际仅执行12h且批记录审核缺失；隔离后ERP/WMS出库拦截失效仍需调查。',
      criteria: '连续5柜次EO残留≤10µg/g且解析温度记录完整在50±5℃、解析时间≥24h',
      metric: 'eo_residue_ug_per_g',
      observation_days: 20,
      action: '更换疏水阀；事后纠正的SOP-ST-005 V4.0于11月28日由DMS生效，新增温度连续记录、超限报警及解析时间/温度联锁。CC-2026-035仍审查中、培训未完成属于整改治理缺口，需完成审批、补充PQ、岗位考核与出库拦截核验，不得称全面有效执行。',
    },
  },
  {
    key: 'E3',
    title: '批IVB-261125-01热合边渗漏（在线检漏剔除3袋）',
    description: 'MES在线检漏剔除3袋热合边渗漏，缺陷集中在加药口侧；同批热合温度记录166℃，低于工艺下限170℃。批30000袋处于评估中，未放行。',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-FP-261127-01',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    evidence_facts: ['MES-SEAL-261125-01', 'MES-LEAK-261125-02'],
    target_state: 'INVESTIGATION',
    hold: { reason: 'PROCESS_DEVIATION', system: 'MES', target: 'IVB-261125-01', quantity: 30000 },
    capa: null,
  },
  {
    key: 'E4',
    title: '制袋车间清洁用水点纯化水微生物限度120cfu/ml',
    description: 'LIMS水系统监测：PW-03取样点120cfu/ml，超出企业限度100cfu/ml。11月12—15日用水影响范围与清洁记录待追溯，不将其他日期批次直接认定为受影响。现仅一次消毒后复检12cfu/ml，既高于CAPA目标10cfu/ml，也缺连续14天各用水点证据，不能确认有效。',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-WATER-261112-01',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    target_state: 'CAPA_IN_PROGRESS',
    hold: { reason: 'MICROBIOLOGICAL', system: 'MES', target: 'PW-03', quantity: 1 },
    capa: {
      title: 'CAPA-2026-038 纯化水循环系统消毒周期不足',
      root_cause: '纯化水循环管路回水温度长期低于65℃巴氏消毒要求，消毒周期由每周延长至每两周未做变更评估，生物膜在PW-03支管死角形成。',
      criteria: '连续14天各用水点微生物限度≤10cfu/ml、回水温度≥65℃记录完整',
      metric: 'pw_micro_cfu_per_ml',
      observation_days: 14,
      action: '恢复每周巴氏消毒并记录回水温度；切除PW-03支管死角；修订SOP-EQ-003纯化水系统操作与消毒规程，消毒周期变更纳入变更控制。',
    },
  },
  {
    key: 'E5',
    title: '膜材批FM-261105-02厚度0.318mm来料检验不合格',
    description: 'IQC按GB/T 6672-2001测得厚度0.318mm，低于0.35±0.03mm下限。该批780kg已拒收隔离，未投入生产；供应商苏州华瑞已启动偏差调查。',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-IQC-261107-02',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    target_state: 'CAPA_IN_PROGRESS',
    hold: { reason: 'MATERIAL_NONCONFORMING', system: 'WMS', target: 'FM-261105-02', quantity: 780 },
    capa: {
      title: 'CAPA-2026-040 膜材供方挤出工艺波动与单一来源风险',
      root_cause: '供方挤出机模头间隙调整未做首件确认，厚度过程能力不足；我方膜材仅一家合格供方，缺少第二供方缓冲。',
      criteria: '连续5批膜材厚度在0.35±0.03mm内且CPK≥1.33；第二供方完成审计与小试三批合格',
      metric: 'film_thickness_cpk',
      observation_days: 45,
      action: '要求供方提交挤出工艺再验证报告；进厂检验增加厚度全幅5点测量；启动变更CC-2026-031新增安徽恒瑞为第二供方。',
    },
  },
  {
    key: 'E6',
    title: '批IVB-261125-01包装工序使用已废止说明书V2.0',
    description: 'DMS版本核查发现包装工位领用的说明书为V2.0（2026-10-01已废止），现行有效版本为V3.0。涉及已包装约9000袋，需评估是否构成标签缺陷并决定召回级别。',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    origin: 'AI_DRAFT',
    dms: 'DMS-VER-261202-01',
    cite_doc: { doc_no: 'SOP-LB-002', version: 'V3.0', quote: '包装工位领用标签与说明书必须扫码校验现行有效版本，废止版本不得流入现场。' },
    target_state: 'OPEN',
    hold: null,
    capa: null,
  },
  {
    key: 'E7',
    title: '批IVB-261120-03袋体容量校准不合格（242ml）',
    description: 'MES在制空袋容量校准：标称250ml，实测242ml（-3.2%）；LIMS于11月19日复核不合格。热合模具有效容积偏差，不是已灌装药液。11月18日取样处于该批生产期间，11月20日为制袋批完成时间。缺连续3批同规格250ml证据，1000ml容量合格结果不能替代。',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-FP-261119-01',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    evidence_facts: ['MES-FILL-261118-01'],
    target_state: 'CAPA_IN_PROGRESS',
    hold: { reason: 'PROCESS_DEVIATION', system: 'MES', target: 'IVB-261120-03', quantity: 18000 },
    capa: {
      title: 'CAPA-2026-043 热合模具有效容积偏差导致袋体容量不足',
      root_cause: '250ml热合模具MD-02定位偏移，热合边侵入袋腔使有效容积偏小；换型后的有效容积校准与首件容量复核缺失。',
      criteria: '连续3批同规格250ml空袋容量在标称容量±1%内，且每2小时袋体容量抽查记录完整；不得用1000ml等其他规格结果替代',
      metric: 'fill_volume_deviation_pct',
      observation_days: 21,
      action: '停用并调整热合模具MD-02定位与热合边尺寸，完成模具有效容积校准和同规格首件容量确认后方可复用；修订SOP-EQ-007热合模具维护规程及SOP-PR-014组装与容量校准操作规程，补充换型复核与定期点检。',
    },
  },
  {
    key: 'E8',
    title: '批IVB-261125-01细菌内毒素0.31EU/ml超出限值',
    description: 'LIMS成品内毒素检查（凝胶法）0.31EU/ml，超出PTR-IVB-2019限值0.25EU/ml。与E3热合渗漏同批，需合并调查是否因密封失效导致灭菌后污染。',
    severity: 'CRITICAL',
    site_id: 'SITE-NT01',
    inspection: 'LIMS-FP-261201-01',
    rule_id: 'RULE_INSPECTION_ABNORMAL',
    target_state: 'CONTAINMENT_IN_PROGRESS',
    hold: { reason: 'MICROBIOLOGICAL', system: 'WMS', target: 'IVB-261125-01', quantity: 30000 },
    capa: null,
  },
]

/** DMS生效与旧版废止共用边界；仅表示源系统状态，不表示变更审批/培训已完成。 */
const EO_SOP_V4_EFFECTIVE_AT = '2026-11-28T00:00:00Z'

/** 受控文件（DMS 主账）。 */
export const DOCUMENTS = [
  { doc_no: 'QM-2026', title: '质量手册（ISO 13485:2016 / 医疗器械生产质量管理规范）', version: 'C.0', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QA-001', title: '成品放行与产品审核放行规程', version: 'V3.0', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QA-004', title: '不合格品控制与让步接收规程', version: 'V2.1', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QA-007', title: '医疗器械召回控制规程', version: 'V2.0', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QA-009', title: '变更控制规程', version: 'V2.2', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QA-012', title: '纠正与预防措施（CAPA）管理规程', version: 'V3.1', category: 'QA', status: 'EFFECTIVE' },
  { doc_no: 'SOP-PR-010', title: '非PVC多层共挤输液袋制袋与热合工艺规程', version: 'V4.0', category: 'PRODUCTION', status: 'EFFECTIVE' },
  { doc_no: 'SOP-PR-014', title: '组合盖组装与袋体容量校准操作规程', version: 'V2.3', category: 'PRODUCTION', status: 'EFFECTIVE' },
  { doc_no: 'SOP-ST-005', title: '环氧乙烷灭菌与解析操作规程', version: 'V4.0', category: 'STERILIZATION', status: 'EFFECTIVE', effective_at: EO_SOP_V4_EFFECTIVE_AT, governance_gap: '治理缺口：DMS已生效但CC-2026-035仍UNDER_REVIEW，培训/PQ未完成；V4事后新增连续记录与联锁，不代表全面合规执行' },
  { doc_no: 'SOP-ST-005', title: '环氧乙烷灭菌与解析操作规程（旧版）', version: 'V3.0', category: 'STERILIZATION', status: 'SUPERSEDED', effective_at: '2025-08-01T00:00:00Z', superseded_until: EO_SOP_V4_EFFECTIVE_AT, note: 'E2发生时有效，已要求解析≥24h、温度50±5℃及批记录审核' },
  { doc_no: 'SOP-QC-021', title: '细菌内毒素检查操作规程（凝胶法）', version: 'V2.0', category: 'QC', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QC-022', title: '不溶性微粒与可见异物检查操作规程', version: 'V2.1', category: 'QC', status: 'EFFECTIVE' },
  { doc_no: 'SOP-QC-025', title: '环氧乙烷残留量测定操作规程（气相色谱法）', version: 'V1.4', category: 'QC', status: 'EFFECTIVE' },
  { doc_no: 'SOP-EQ-003', title: '纯化水系统操作、消毒与维护规程', version: 'V3.0', category: 'EQUIPMENT', status: 'EFFECTIVE' },
  { doc_no: 'SOP-EQ-007', title: '热合模具预防性维护与有效容积校准规程', version: 'V2.0', category: 'EQUIPMENT', status: 'EFFECTIVE' },
  { doc_no: 'VAL-ST-2026-01', title: '环氧乙烷灭菌确认报告（IQ/OQ/PQ，ISO 11135:2014）', version: 'V1.0', category: 'VALIDATION', status: 'EFFECTIVE' },
  { doc_no: 'VAL-PK-2026-02', title: '包装密封完整性验证报告（YY/T 0681系列）', version: 'V1.0', category: 'VALIDATION', status: 'EFFECTIVE' },
  { doc_no: 'SOP-LB-002', title: '标签与说明书管理及UDI赋码规程', version: 'V3.0', category: 'LABELING', status: 'EFFECTIVE' },
  { doc_no: 'SOP-LB-002', title: '标签与说明书管理及UDI赋码规程（旧版）', version: 'V2.0', category: 'LABELING', status: 'SUPERSEDED' },
  { doc_no: 'SOP-QA-015', title: '供应商审计与合格供方管理规程', version: 'V1.2', category: 'QA', status: 'DRAFT' },
]

/** 检验规程。 */
export const INSPECTION_SPECS = [
  { spec_no: 'PTR-IVB-2019', test_code: 'EO-RESIDUE', version: 'V2.0', name: '环氧乙烷残留量', limit: '≤10µg/g', method: 'GB/T 14233.1-2022' },
  { spec_no: 'PTR-IVB-2019', test_code: 'VISIBLE-PARTICLE', version: 'V2.0', name: '可见异物', limit: '不得检出', method: '中国药典2025年版通则0904' },
  { spec_no: 'PTR-IVB-2019', test_code: 'SUBVISIBLE-PARTICLE', version: 'V2.0', name: '不溶性微粒', limit: '≥10µm ≤25粒/ml；≥25µm ≤3粒/ml', method: '中国药典2025年版通则0903' },
  { spec_no: 'PTR-IVB-2019', test_code: 'ENDOTOXIN', version: 'V2.0', name: '细菌内毒素', limit: '≤0.25EU/ml', method: '中国药典2025年版通则1143' },
  { spec_no: 'PTR-IVB-2019', test_code: 'STERILITY', version: 'V2.0', name: '无菌', limit: '无菌生长', method: '中国药典2025年版通则1101' },
  { spec_no: 'PTR-IVB-2019', test_code: 'SEAL-INTEGRITY', version: 'V2.0', name: '密封完整性', limit: '0袋渗漏', method: 'YY/T 0681.4-2021 染色液穿透法' },
  { spec_no: 'PTR-IVB-2019', test_code: 'FILL-VOLUME', version: 'V2.0', name: '袋体容量校准', limit: '标称容量±3%', method: 'PTR-IVB-2019附录A 空袋注水称量法' },
  { spec_no: 'MAT-FILM-SPEC', test_code: 'THICKNESS', version: 'V1.1', name: '膜材厚度', limit: '0.35±0.03mm', method: 'GB/T 6672-2001' },
  { spec_no: 'PW-SPEC-2026', test_code: 'MICRO-LIMIT', version: 'V1.0', name: '纯化水微生物限度', limit: '≤100cfu/ml（警戒限50cfu/ml）', method: '中国药典2025年版通则1105' },
]

/** 培训（LMS 主账）：V4培训未完成是事后整改缺口，不能倒推为11/20偏离V3的原因。 */
export const TRAININGS = [
  { employee_ref: 'EMP-0117', employee_name: '陆明', post: '制袋与热合操作员', course_ref: 'CRS-GMP-STERILE-2026', course_name: '医疗器械生产质量管理规范附录无菌医疗器械', status: 'QUALIFIED', assessed_at: '2026-03-12T06:00:00Z', assessment_ref: 'EXAM-260312-0117', score: 92 },
  { employee_ref: 'EMP-0117', employee_name: '陆明', post: '制袋与热合操作员', course_ref: 'CRS-SEAL-2026', course_name: '热合工艺参数与在线检漏', status: 'QUALIFIED', assessed_at: '2026-04-08T06:00:00Z', assessment_ref: 'EXAM-260408-0117', score: 88 },
  { employee_ref: 'EMP-0203', employee_name: '何军', post: '灭菌柜操作员', course_ref: 'CRS-EO-ST-005-V3', course_name: 'SOP-ST-005 V3.0 环氧乙烷灭菌与解析', status: 'QUALIFIED', assessed_at: '2025-11-20T06:00:00Z', assessment_ref: 'EXAM-251120-0203', score: 90 },
  { employee_ref: 'EMP-0203', employee_name: '何军', post: '灭菌柜操作员', course_ref: 'CRS-EO-ST-005-V4', course_name: 'SOP-ST-005 V4.0 新增温度连续记录与解析时间/温度联锁', status: 'ASSIGNED', assessed_at: null, assessment_ref: null, score: null, note: 'V4.0于2026-11-28由DMS生效，灭菌岗位培训尚未完成是整改缺口；不是11月20日执行12h的事前原因，V3已要求≥24h' },
  { employee_ref: 'EMP-0305', employee_name: '吴倩', post: 'QC检验员', course_ref: 'CRS-ENDOTOXIN-2026', course_name: '细菌内毒素检查（凝胶法）实操考核', status: 'QUALIFIED', assessed_at: '2026-05-16T06:00:00Z', assessment_ref: 'EXAM-260516-0305', score: 95 },
  { employee_ref: 'EMP-0305', employee_name: '吴倩', post: 'QC检验员', course_ref: 'CRS-GC-EO-2026', course_name: '气相色谱法测定环氧乙烷残留', status: 'QUALIFIED', assessed_at: '2026-06-11T06:00:00Z', assessment_ref: 'EXAM-260611-0305', score: 91 },
  { employee_ref: 'EMP-0410', employee_name: '沈静', post: 'QA放行负责人', course_ref: 'CRS-RELEASE-2026', course_name: '成品放行与UDI赋码审核', status: 'QUALIFIED', assessed_at: '2026-02-26T06:00:00Z', assessment_ref: 'EXAM-260226-0410', score: 96 },
  { employee_ref: 'EMP-0410', employee_name: '沈静', post: 'QA放行负责人', course_ref: 'CRS-RECALL-2026', course_name: '医疗器械召回管理办法与召回演练', status: 'QUALIFIED', assessed_at: '2026-07-09T06:00:00Z', assessment_ref: 'EXAM-260709-0410', score: 93 },
  { employee_ref: 'EMP-0512', employee_name: '孙浩', post: '仓储保管员', course_ref: 'CRS-WMS-HOLD-2026', course_name: '批号冻结/放行状态操作与账实核对', status: 'QUALIFIED', assessed_at: '2026-04-22T06:00:00Z', assessment_ref: 'EXAM-260422-0512', score: 87 },
  { employee_ref: 'EMP-0618', employee_name: '周敏', post: '采购员', course_ref: 'CRS-SUPPLIER-2026', course_name: '供应商审计与进厂检验抽样', status: 'EXPIRED', assessed_at: '2025-06-18T06:00:00Z', assessment_ref: 'EXAM-250618-0618', score: 85, note: '年度复训到期，资质失效阻断其签署' },
]

/** 变更控制。 */
export const CHANGES = [
  { ref: 'CC-2026-031', title: '新增安徽恒瑞医用膜材有限公司为三层共挤膜第二供方', change_type: 'SUPPLIER', target_state: 'APPROVED', blocked_note: '采购员周敏 CRS-SUPPLIER-2026 年度复训已过期，培训守卫阻断生效（TRAINING_INCOMPLETE），待复训合格后放行', reason: '单一供方风险（E5）：膜材厚度波动无缓冲库存，需第二供方保障供应与质量', training_course: 'CRS-SUPPLIER-2026', impact: '进厂检验方案增加全幅5点测厚；小试三批合格后纳入合格供方名录', regulation: '《医疗器械生产质量管理规范》（2025年第107号，2026-11-01施行）采购与原材料管理；产品适用性待复核' },
  { ref: 'CC-2026-035', title: 'EO解析控制纠正：在V3既有≥24h、50±5℃要求上新增连续记录与联锁', change_type: 'PROCESS', target_state: 'UNDER_REVIEW', blocked_note: '治理缺口（故意保留）：CC仍审查中，DMS却于11月28日将V4标为生效；审批、培训与补充PQ尚未完成，不是合规闭环', reason: 'E2偏离当时有效V3要求且审核缺失，V4为事后纠正而非将原12h标准升为24h', training_course: 'CRS-EO-ST-005-V4', impact: 'SOP-ST-005 V4.0新增解析温度曲线、时间强制字段与联锁；灭菌确认需补充PQ并完成培训', regulation: '《医疗器械生产质量管理规范》（2025年第107号，2026-11-01施行）变更控制与验证确认；无菌附录适用性待复核' },
  { ref: 'CC-2026-038', title: '标签与说明书升版V3.0：增加EO灭菌警示与UDI载体要求', change_type: 'DOCUMENT', target_state: 'EFFECTIVE', reason: '注册变更与UDI实施要求，旧版V2.0自2026-10-01废止', training_course: 'CRS-RELEASE-2026', impact: '包装工位领料强制扫码校验版本；废止版本回收销毁并留痕', regulation: '《医疗器械唯一标识系统规则》及产品分步实施范围，适用性待复核' },
  { ref: 'CC-2026-042', title: '纯化水消毒周期由每两周恢复为每周并切除PW-03支管死角', change_type: 'EQUIPMENT', target_state: 'APPROVED', reason: 'E4根因：消毒周期延长未做变更评估导致生物膜', training_course: 'CRS-GMP-STERILE-2026', impact: 'SOP-EQ-003修订消毒要求；回水温度连续记录；消毒周期变更纳入变更控制清单，尚缺有效性验证', regulation: '《医疗器械生产质量管理规范》（2025年第107号，2026-11-01施行）厂房设施与变更控制；无菌附录适用性待复核' },
]

/** 风险项（ISO 14971 思路）。 */
export const RISKS = [
  { title: '环氧乙烷残留超出产品技术要求限值', category: 'PROCESS', severity: 'CRITICAL', target_state: 'IDENTIFIED', mitigation: '解析时间≥24h、温度50±5℃连续记录与超限报警；每柜次成品EO残留放行检验；出库拦截复核', residual: '待验证：现有3.4µg/g同批复检及1.8µg/g另一柜次结果不足连续5柜次，培训、PQ及错误出库调查未闭环', regulation: 'GB/T 16886.7（版本与产品适用性待复核）' },
  { title: '热合密封失效导致无菌屏障破坏', category: 'PROCESS', severity: 'CRITICAL', target_state: 'IDENTIFIED', mitigation: '热合温度175±5℃在线监控与超限停机；100%在线检漏；每批染色液穿透法密封完整性抽检', residual: '待验证：30000袋剔除3袋不能证明剩余批合格，E3调查与同批E8内毒素超限未闭环，未放行', regulation: 'YY/T 0681 / ISO 11607（版本与产品适用性待复核）' },
  { title: '制袋环境或原材料带入纤维状可见异物', category: 'PROCESS', severity: 'MAJOR', target_state: 'IDENTIFIED', mitigation: '隔离批次、异物鉴别与环境比对；检查过滤材料与清洁效果，评估原材料及取样环节', residual: '待验证：E1仅为制袋环境纤维污染假设，缺根因确认及连续3批同规格成品证据，不能宣称风险已接受', regulation: '企业PTR-IVB-2019（模拟）；空袋检验方法适用性待复核' },
  { title: '膜材单一供方导致供应与质量波动无缓冲', category: 'SUPPLY', severity: 'MAJOR', target_state: 'IDENTIFIED', mitigation: '变更CC-2026-031拟新增第二供方；关键物料安全库存待评估', residual: '待验证：第二供方已完成现场审计但缺陷未关闭、小试三批尚未完成，变更受培训守卫阻断', regulation: '《医疗器械生产质量管理规范》（2025年第107号，2026-11-01施行）采购与原材料管理' },
  { title: '纯化水系统生物膜导致微生物污染', category: 'UTILITY', severity: 'MAJOR', target_state: 'IDENTIFIED', mitigation: '每周巴氏消毒、回水温度≥65℃连续记录、切除支管死角、用水点轮换监测', residual: '待验证：仅一次PW-03消毒后复检12cfu/ml，不满足连续14天各点≤10cfu/ml的CAPA标准', regulation: '企业PW-SPEC-2026（模拟）；工艺用水适用性待复核' },
  { title: '标签/说明书版本错误导致使用信息缺失', category: 'LABELING', severity: 'MAJOR', target_state: 'IDENTIFIED', mitigation: '包装工位扫码校验版本（待实施）；废止版本回收销毁留痕', residual: 'E6调查中，尚未完成风险评估', regulation: '《医疗器械说明书和标签管理规定》（版本与产品适用性待复核）' },
]

/** 审计与监管检查。findings 为结构化数组，关闭审计要求全部缺陷已关闭。 */
export const AUDITS = [
  {
    title: '2026年度内部质量体系审核（ISO 13485:2016 全条款）',
    scope: '设计开发、采购、生产、灭菌、检验、放行、上市后监督',
    target_state: 'REPORTED',
    audited_at: '2026-08-18',
    lead_auditor: '顾建华',
    findings: [
      { code: 'IA-2026-01', clause: 'ISO 13485:2016 6.2.2', description: '灭菌岗位培训档案未及时更新至SOP-ST-005 V3.0', severity: 'MINOR', status: 'CLOSED', action: '补齐何军V3.0培训考核记录', closed_at: '2026-09-05' },
      { code: 'IA-2026-02', clause: '医疗器械生产质量管理规范附录无菌医疗器械 工艺用水（适用版本待复核）', description: '纯化水消毒周期由每周延长至每两周未做变更评估', severity: 'MAJOR', status: 'OPEN', action: 'CC-2026-042仍待生效，恢复消毒及切除死角后仅一次12cfu/ml复检；连续14天有效性证据不足，不得关闭', closed_at: null },
      { code: 'IA-2026-03', clause: 'ISO 13485:2016 7.5.1', description: '解析房温度无连续记录，仅人工每2小时抄表', severity: 'MAJOR', status: 'OPEN', action: '拟加装连续记录仪与报警，CC-2026-035仍审查中且培训、补充PQ与连续5柜次证据不足；DMS先行生效是治理缺口，待验证关闭', closed_at: null },
    ],
  },
  {
    title: '供应商现场审计：苏州华瑞医用膜材有限公司',
    scope: '挤出工艺、过程检验、变更通知、追溯',
    target_state: 'CLOSED',
    audited_at: '2026-08-12',
    lead_auditor: '沈静',
    findings: [
      { code: 'SA-HR-01', clause: 'ISO 13485:2016 7.4.1', description: '挤出机模头间隙调整无首件确认记录', severity: 'MAJOR', status: 'CLOSED', action: '供方提交首件确认作业指导书与3批记录', closed_at: '2026-09-10' },
      { code: 'SA-HR-02', clause: 'ISO 13485:2016 8.4', description: '膜材厚度未统计过程能力CPK', severity: 'MINOR', status: 'CLOSED', action: '供方提供近6批厚度CPK=1.21，承诺提升至1.33', closed_at: '2026-09-10' },
    ],
  },
  {
    title: '供应商现场审计：安徽恒瑞医用膜材有限公司（第二供方准入）',
    scope: '洁净车间、挤出与分切、检验能力、质量体系',
    target_state: 'REPORTED',
    audited_at: '2026-11-26',
    lead_auditor: '沈静',
    findings: [
      { code: 'SA-AH-01', clause: 'ISO 13485:2016 7.5.3', description: '留样观察记录不完整，缺2026年7-9月加速老化数据', severity: 'MINOR', status: 'OPEN', action: '待补交留样观察记录并完成小试三批合格后关闭', closed_at: null },
    ],
  },
  {
    title: '江苏省药监局南通检查分局飞行检查整改',
    scope: '无菌医疗器械附录：灭菌确认、工艺用水、批记录可追溯',
    target_state: 'IN_PROGRESS',
    audited_at: '2026-11-18',
    lead_auditor: '江苏省药监局南通检查分局（外部）',
    findings: [
      { code: 'FJ-2026-01', clause: '医疗器械生产质量管理规范附录无菌医疗器械 灭菌过程确认（适用版本待复核）', observed_at: '2026-11-22', description: '11/18检查启动后，11/22补充发现EO-261120-01仅解析12h，偏离当时有效V3要求≥24h；并非在11/18已知未来柜次结果', severity: 'MAJOR', status: 'OPEN', action: 'CC-2026-035工艺变更+补充PQ，整改报告2026-12-02已提交，待复查', closed_at: null },
      { code: 'FJ-2026-02', clause: '医疗器械生产质量管理规范 机构与人员', observed_at: '2026-12-02', description: '12/02整改资料复查：DMS已于11/28生效V4，但灭菌岗位V4培训未完成、授权未同步，是事后整改缺口', severity: 'MAJOR', status: 'OPEN', action: '完成SOP-ST-005 V4.0培训考核并更新岗位授权清单，复核CC-2026-035审批与DMS生效关系', closed_at: null },
    ],
  },
]

/** 委托生产（1000ml 规格部分工序受托）。 */
export const CONTRACT_MANUFACTURING = {
  principal: '南通瑞康医用高分子有限公司',
  trustee: '苏州康宁医用制品有限公司（模拟）',
  product_ref: 'IVB-1000',
  scope: '1000ml袋制袋与热合工序受托，灭菌与放行仍由委托方完成',
  agreement: '委托生产质量协议 QA-2026-007（2026-09-01签订）',
  lot_ref: 'IVB-261203-01',
  note: '法定召回责任始终由委托方（注册人）承担，不因合同条款转移；受托方不得自行变更工艺与标签',
  agreement_facts: [
    { id: 'ERP-CM-260901-01', kind: 'CONTRACT_MANUFACTURING_AGREEMENT', occurred_at: '2026-09-01T02:00:00Z', payload: { agreement_ref: 'CM-AGR-2026-007', quality_agreement_ref: 'QA-2026-007', principal: '南通瑞康医用高分子有限公司', contractor: '苏州康宁医用制品有限公司（模拟）', product_ref: 'IVB-1000', scope: '制袋与热合工序受托', contracted_at: '2026-09-01', statutory_recall_party: 'PRINCIPAL' } },
    { id: 'ERP-CM-261203-02', kind: 'CONTRACT_PRODUCTION_REPORT', occurred_at: '2026-12-03T09:00:00Z', payload: { agreement_ref: 'CM-AGR-2026-007', lot_ref: 'IVB-261203-01', quantity: 6000, unit: '袋', contractor_inspection_ref: 'KN-CO-261203-01', label_review_version: 'SOP-LB-002 V3.0', principal_supervision: '委托方QA现场监督热合首件确认与清场', retention_sample: '委托方留样60袋，留样期至2030-12-02' } },
  ],
}

/** 二级召回：批IVB-261120-03，EO残留超标。数量五类互斥且守恒。 */
export const RECALL = {
  event_key: 'E2',
  recall_level: 'LEVEL_2',
  scope: '批IVB-261120-03（18000袋，其中12000袋已发货至江海医药商业、通城医疗器械销售、泰州市仁济医院）',
  started_at: '2026-11-27T02:00:00Z',
  basis: '企业模拟风险评估拟按医疗器械二级召回处置；《医疗器械召回管理办法》的版本、分级及报告适用性待复核，不引用未核实条号或套用食品时钟。ERP保留事实，待器械行业契约核验。',
  delay_note: '11月22日知悉风险并隔离时尚未发货，11月24—26日仍错误出库，11月27日才启动召回并报告；保留迟报与源控制失效负例，不重置risk_known_at或声称法定时限合规。',
  milestones: {
    risk_known_at: '2026-11-22T06:20:00Z',
    plan_reported_at: '2026-11-27T03:00:00Z',
    last_progress_report_at: '2026-12-04T02:00:00Z',
    sold_to_consumers: true,
    notification_sufficient: false,
    notification_failed_at: '2026-11-27T08:00:00Z',
    progress_report_exempt: false,
  },
  notification_note: '2026-11-27 首次向泰州市仁济医院发送召回通知未送达（传真失败），2026-11-28 补送达并取得回执；已使用部分无法通知到患者，需发布公众警示信息',
  quantities: {
    as_of: '2026-12-06T00:00:00Z',
    affected_quantity: 18000,
    unit: '袋',
    // 平台要求同一核算单元只能归入一个互斥类别，因此按「成品批 + 发运单」
    // 建核算单元：厂内库存与三张发运单各自一个状态，合计仍为 18000 袋。
    allocations: [
      { lot_ref: 'IVB-261120-03', quantity: 6000, unit: '袋', category: 'INVENTORY_HELD' },
      { lot_ref: 'IVB-261120-03/SO-261122-0308', quantity: 6000, unit: '袋', category: 'RECOVERED_PENDING_DISPOSAL' },
      { lot_ref: 'IVB-261120-03/SO-261123-0312', quantity: 3600, unit: '袋', category: 'IN_TRANSIT_CONTROLLED' },
      { lot_ref: 'IVB-261120-03/SO-261125-0319', quantity: 2400, unit: '袋', category: 'UNRECOVERED' },
    ],
    explanations: [],
  },
  progress_reports: [
    { reported_at: '2026-11-28T02:00:00Z', summary: '第1次进展报告：已向3家经营/使用单位发出通知，但仁济医院传真失败，补送达回执待取得；江海医药商业6000袋退回待销毁，通城3600袋就地控制待运回。迟报调查未闭环' },
    { reported_at: '2026-12-04T02:00:00Z', summary: '第2次进展报告：累计回收6000袋（江海医药商业，待销毁），在途控制3600袋（通城），泰州市仁济医院2400袋中1800袋已使用、600袋待回收；厂内6000袋冻结' },
  ],
}

export const FINISHED_INVENTORY = LOTS.filter(lot => lot.kind === 'FINISHED').map(lot => {
  const shipped = SHIPMENTS.filter(item => item.lot_ref === lot.lot_ref)
    .reduce((sum, item) => sum + item.quantity, 0)
  const returned = RECALL.quantities.allocations.filter(item =>
    item.lot_ref.split('/')[0] === lot.lot_ref && item.category === 'RECOVERED_PENDING_DISPOSAL')
    .reduce((sum, item) => sum + item.quantity, 0)
  const quantity = lot.quantity - shipped + returned
  const held = lot.hold ? quantity : returned
  return {
    lot_ref: lot.lot_ref, product_ref: lot.product_ref, site_id: lot.site_id,
    as_of: RECALL.quantities.as_of, quantity, unit: lot.unit,
    shipped_quantity: shipped, returned_quarantine_quantity: returned,
    held_quantity: held, available_quantity: quantity - held,
    stock_status: lot.hold ? 'HELD' : 'RELEASED',
    ...(lot.hold ? { hold_note: lot.hold } : {}),
  }
})

/** 其余源系统事实：DMS 版本核查、HR 资质、OA 履职、ERP 主数据补充。 */
export const EXTRA_FACTS = [
  { id: 'ERP-SO-261204-0402', system: 'ERP', kind: 'SALES_ORDER', occurred_at: '2026-12-04T08:00:00Z', payload: { order: 'SO-261204-0402', lot_ref: 'IVB-261203-01', customer: '康宁医疗供应链（苏州）有限公司', quantity: 3000, unit: '袋', status: 'BLOCKED_PENDING_RELEASE', note: '仅为客户订单，灭菌解析与无菌检查尚未完成，未生成发货事实；截至12/6全批6000袋仍未放行' } },
  { id: 'DMS-VER-261202-01', system: 'DMS', kind: 'DOCUMENT_VERSION_CHECK', occurred_at: '2026-12-02T01:30:00Z', payload: { doc_no: 'SOP-LB-002', effective_version: 'V3.0', obsolete_version: 'V2.0', obsolete_since: '2026-10-01', found_at: '包装工位PB-02', lot_ref: 'IVB-261125-01', affected_quantity: 9000, unit: '袋', check_result: 'OBSOLETE_VERSION_IN_USE' } },
  { id: 'DMS-DOC-261128-01', system: 'DMS', kind: 'DOCUMENT_EFFECTIVE', occurred_at: EO_SOP_V4_EFFECTIVE_AT, payload: { doc_no: 'SOP-ST-005', version: 'V4.0', supersedes: 'V3.0', effective_at: EO_SOP_V4_EFFECTIVE_AT, change_ref: 'CC-2026-035', approved_by: '顾建华', governance_gap: '治理缺口：仅DMS文件审批生效，CC-2026-035仍UNDER_REVIEW且岗位培训与补充PQ未完成，不等于变更合规完成或全面有效执行' } },
  { id: 'HR-LIC-261201-01', system: 'HR', kind: 'POSITION_LICENSE', occurred_at: '2026-12-01T01:00:00Z', payload: { subject_ref: 'operator@example.test', employee_ref: 'EMP-0117', subject_name: '陆明', post: '制袋与热合操作员', license_no: 'RK-POST-2025-0117（模拟）', expires_at: '2026-11-30T00:00:00Z', as_of: '2026-12-01T01:00:00Z', note: '上岗证到期未复审，HR已通知人事部安排复训' } },
  { id: 'HR-HEALTH-261015-01', system: 'HR', kind: 'HEALTH_CERTIFICATE', occurred_at: '2026-10-15T01:00:00Z', payload: { subject_ref: 'EMP-0203', subject_name: '何军', post: '灭菌柜操作员', health_cert_no: 'NT-JK-261015-0203（模拟）', expires_at: '2027-10-14T00:00:00Z', as_of: '2026-10-15T01:00:00Z' } },
  // 保留源记录ID；柜次11/20开始、11/21解析结束，完整批记录审核不能早于过程完成。
  { id: 'OA-DUTY-261120-01', system: 'OA', kind: 'DUTY_CHECK', occurred_at: '2026-11-21T10:00:00Z', payload: { duty_type: 'DAILY', duty_status: 'MISSED', post: '灭菌柜次记录审核', subject_ref: 'EMP-0203', owner_name: '何军', due_at: '2026-11-21T09:00:00Z', cycle_ref: 'EO-261120-01', note: '11月21日应审核已完成解析的柜次记录却未执行，解析偏离未被及时发现' } },
  { id: 'OA-DUTY-261130-02', system: 'OA', kind: 'DUTY_CHECK', occurred_at: '2026-12-05T02:00:00Z', payload: { duty_type: 'MONTHLY', duty_status: 'LATE', post: '培训档案与岗位授权核对', owner_name: '林芳', due_at: '2026-11-30T09:00:00Z', performed_at: '2026-12-05T02:00:00Z', evidence_ref: 'OA-M-261130-004', note: '迟做5天，灭菌岗位V4.0培训仍未完成' } },
  { id: 'OA-DUTY-261205-03', system: 'OA', kind: 'DUTY_CHECK', occurred_at: '2026-12-05T08:30:00Z', payload: { duty_type: 'DAILY', duty_status: 'COMPLETED', post: '车间QA巡检', owner_name: '陆明', due_at: '2026-12-05T08:00:00Z', performed_at: '2026-12-05T08:30:00Z', performed_by: '陆明', signed_by: '陆明', evidence_ref: 'OA-D-261205-011', items: '制袋间压差12.5Pa、温度22.4℃、湿度48%；热合工位首件确认；清场合格证核对' } },
]

/**
 * 人员资质与履职事件：由 HR/OA 事实经确定性规则触发。
 * E9 的 subject_ref 是平台账号邮箱，因此形成对陆明的 G3 签署阻断；
 * E10 的责任人在 OA 中只有姓名，平台不猜测对应账号，只作为报警存在。
 */
export const PERSONNEL_EVENTS = [
  {
    key: 'E9',
    system: 'HR',
    fact: 'HR-LIC-261201-01',
    rule_id: 'RULE_LICENSE_EXPIRED',
    severity: 'MAJOR',
    site_id: 'SITE-NT01',
    title: '制袋与热合操作员陆明上岗证到期未复审',
    description: 'HR岗位证照核查：陆明（EMP-0117）上岗证RK-POST-2025-0117（模拟）有效期至2026-11-30，2026-12-01核查时已过期。人事部已通知安排复训与复审，复审合格前该人员不得签署放行、召回与有效性确认。',
  },
  {
    key: 'E10',
    system: 'OA',
    fact: 'OA-DUTY-2026-11-21-03',
    rule_id: 'RULE_DUTY_MISSED',
    severity: 'MAJOR',
    site_id: 'SITE-NT02',
    title: '灭菌柜次记录审核履职缺失（EO-261120-01）',
    description: 'OA履职核查：2026-11-21灭菌柜次记录审核（责任人何军）当日未执行，柜次EO-261120-01的解析偏离未被及时发现，与E2环氧乙烷残留超标事件相关。OA以姓名记录责任人，未提供平台账号标识，平台不猜测对应人员，本事件作为报警存在、不阻断任何账号。',
  },
]

/** 履职链（OA 真实履职事实）。 */
export const DUTY_FACTS = [
  { duty: 'DAILY', post: '车间QA巡检', owner: '陆明', date: '2026-12-05', items: '制袋间压差12.5Pa、温度22.4℃、湿度48%；热合工位首件确认；清场合格证核对', result: 'DONE', evidence: 'OA巡检单 OA-D-261205-011' },
  { duty: 'DAILY', post: '灭菌柜次记录审核', owner: '何军', date: '2026-12-05', items: 'EO-261204-01柜次温度/湿度/浓度/解析时间曲线核对；仅完成工艺记录审核，无菌检查培养中，批次未放行', result: 'DONE', evidence: 'OA巡检单 OA-D-261205-008' },
  { duty: 'DAILY', post: '灭菌柜次记录审核', owner: '何军', date: '2026-11-21', items: 'EO-261120-01柜次记录审核', result: 'MISSED', evidence: null, note: '11/20开始的柜次在11/21解析结束后应审核，未执行——E2履职缺口' },
  { duty: 'WEEKLY', post: '质量周回顾', owner: '沈静', date: '2026-12-01', items: '本周8起事件、3起围堵、1起二级召回进展；供应商来料合格率98.2%', result: 'DONE', evidence: 'OA周报 OA-W-261201-003' },
  { duty: 'WEEKLY', post: '纯化水系统监测回顾', owner: '吴倩', date: '2026-11-24', items: '各用水点微生物限度趋势、回水温度记录', result: 'DONE', evidence: 'OA周报 OA-W-261124-006' },
  { duty: 'MONTHLY', post: '管理评审输入', owner: '顾建华', date: '2026-12-02', items: '质量目标达成、CAPA有效性、召回与监管检查整改、供应商绩效', result: 'DONE', evidence: 'OA月报 OA-M-261202-001' },
  { duty: 'MONTHLY', post: '培训档案与岗位授权核对', owner: '林芳', date: '2026-11-30', items: '灭菌岗位SOP-ST-005 V4.0培训完成情况', result: 'LATE', evidence: 'OA月报 OA-M-261130-004', note: '迟做5天，灭菌岗位V4.0培训仍未完成' },
]

/** 保存策略：产品寿命与有效期后延长期分开；企业5年与寿命期取更晚，法律保全优先。 */
export const RETENTION = {
  product_ref: 'IVB-250',
  shelf_life_months: 24,
  months_after_shelf_life: 0,
  retain_years_after_release: 5,
  basis: '《医疗器械生产质量管理规范》（2025年第107号，2026-11-01施行）第45—46条：记录至少覆盖企业规定寿命期，放行后不少于2年，电子备份同等保存。企业加严为放行后5年与产品寿命期24个月取更晚；有效期后额外延长0个月，不将寿命期再加24个月。法律保全解除前不得处置',
  legal_hold: '批IVB-261120-03因二级召回与监管调查处于法律保全状态，保全解除前不得处置',
}