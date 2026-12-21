import type { PageLoad } from './$types';
import { infoOAuthPolicy, listGroupsOAuthPolicy } from '#lib/client/index.ts';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ params, fetch }) => {
  const resPromise = infoOAuthPolicy({
    fetch,
    path: { uuid: params.uuid }
  });

  const groupsPromise = listGroupsOAuthPolicy({ fetch }).then(
    ({ data }) => data
  );

  return {
    groupsPromise,
    managed: loadManaged(fetch),
    policyRes: resPromise,
    uuid: params.uuid
  };
};
