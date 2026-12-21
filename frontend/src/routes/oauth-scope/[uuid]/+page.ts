import type { PageLoad } from './$types';
import { infoOAuthScope, listPoliciesOAuthScope } from '#lib/client/index.ts';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ params, fetch }) => {
  const resPromise = infoOAuthScope({
    fetch,
    path: { uuid: params.uuid }
  });

  const policiesPromise = listPoliciesOAuthScope({ fetch }).then(
    ({ data }) => data
  );

  return {
    managed: loadManaged(fetch),
    policiesPromise,
    scopeRes: resPromise,
    uuid: params.uuid
  };
};
