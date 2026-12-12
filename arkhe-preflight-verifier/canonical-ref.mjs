import assert from 'node:assert/strict';
import { createAngularI18n } from '@arkhe/i18n-pt-br/angular';
import preflightCatalog from '@arkhe/i18n-pt-br/catalogs/preflight' with { type: 'json' };

export const CANONICAL_APP = {
  packageName: '@arkhe/preflight-ui',
  canonicalRepo: 'rafael-arkhe/arkhe-chain',
  canonicalPath: 'apps/preflight',
  i18nDomain: 'preflight',
  a11yPackage: '@arkhe/preflight-a11y',
};

const i18n = createAngularI18n(preflightCatalog);

if (process.argv.includes('--check')) {
  assert.equal(i18n.locale, 'pt-br');
  assert.equal(i18n.syncDocumentLang(), 'pt-BR');
  assert.ok(i18n.t('meta.title').includes('Arkhe Preflight'));
  assert.equal(i18n.t('header.title'), 'Arkhe Preflight Studio');
  console.log(
    `[canonical-consumer] ${CANONICAL_APP.packageName} -> ${CANONICAL_APP.canonicalRepo}/${CANONICAL_APP.canonicalPath} (pt-BR OK)`,
  );
} else {
  console.log(JSON.stringify({ ...CANONICAL_APP, locale: i18n.locale, title: i18n.t('meta.title') }, null, 2));
}
