import { expect } from '@playwright/test';
import { test } from '#test_helpers/e2e-fixture.ts';
import { seedManaged, setupSession } from '#test_helpers/session.ts';
import { gotoReady } from '#test_helpers/layout.ts';

const NOTICE = 'Values managed by Kubernetes cannot be edited here.';

test.describe('objects managed by Kubernetes', () => {
  test.beforeEach(async ({ context }) => {
    await setupSession(context);
    await seedManaged(context);
  });

  test('locks the managed fields of a client', async ({ page }) => {
    await gotoReady(page, '/oauth-client/client-1');

    await expect(page.getByText(NOTICE)).toBeVisible();
    await expect(page.getByPlaceholder('Enter client name')).toBeDisabled();
    await expect(
      page.getByRole('switch', { name: 'Require PKCE' })
    ).toBeEnabled();
    await expect(
      page.getByRole('button', { name: 'Regenerate' })
    ).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Delete' })).toBeDisabled();
  });

  test('locks name and permissions of a group', async ({ page }) => {
    await gotoReady(page, '/groups/group-staff');

    await expect(page.getByText(NOTICE)).toBeVisible();
    await expect(page.getByPlaceholder('Enter group name')).toBeDisabled();
    await expect(
      page.getByRole('checkbox', { name: 'List APODs' })
    ).toBeDisabled();
  });

  test('locks a managed member but not the other ones', async ({ page }) => {
    await gotoReady(page, '/groups/group-admins');

    await expect(page.getByText(NOTICE)).toBeVisible();
    const members = page.getByRole('combobox').first();
    await expect(members).toHaveText('Bob User');
    await members.click();

    await expect(
      page.getByRole('option', { name: 'Bob User' })
    ).toHaveAttribute('aria-disabled', 'true');
    await page.getByRole('option', { name: 'Cara User' }).click();
    await expect(members).toHaveText('Bob User, Cara User');
  });

  test('locks the mappings but not the default of a policy', async ({
    page
  }) => {
    await gotoReady(page, '/oauth-policy/policy-1');

    await expect(page.getByText(NOTICE)).toBeVisible();
    await expect(page.getByPlaceholder('Claim value')).toBeDisabled();
    await expect(page.getByPlaceholder('Enter default value')).toBeEnabled();
  });
});

test('keeps everything editable without managed resources', async ({
  context,
  page
}) => {
  await setupSession(context);
  await gotoReady(page, '/oauth-client/client-1');

  await expect(page.getByPlaceholder('Enter client name')).toBeEnabled();
  await expect(page.getByText(NOTICE)).toHaveCount(0);
});
