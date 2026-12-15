import { expect } from '@playwright/test';
import { test } from '#test_helpers/e2e-fixture.ts';
import { setupSession } from '#test_helpers/session.ts';
import { expectNoHorizontalOverflow, gotoReady } from '#test_helpers/layout.ts';

test.beforeEach(async ({ context }) => setupSession(context));

test('redirects /apod to today', async ({ page }) => {
  await gotoReady(page, '/apod');
  await expect(page).toHaveURL(/\/apod\/\d{4}-\d{2}-\d{2}/);
});

test.describe('apod today', () => {
  test('shows the selected image of the day', async ({ page }) => {
    await gotoReady(page, '/apod');

    await expect(page.getByRole('tab', { name: 'Today' })).toBeVisible();
    await expect(page.getByRole('tab', { name: 'Library' })).toBeVisible();
    await expect(page.getByText('Spiral Galaxy')).toBeVisible();
    // The mocked image is already chosen, so the control offers to deselect.
    await expect(page.getByRole('button', { name: 'Deselect' })).toBeVisible();
    await expectNoHorizontalOverflow(page);
  });

  test('switches to the library tab', async ({ page }) => {
    await gotoReady(page, '/apod');
    await page.getByRole('tab', { name: 'Library' }).click();

    await expect(page).toHaveURL(/\/apod\/list/);
  });

  test('loads a specific date directly', async ({ page }) => {
    await gotoReady(page, '/apod/2024-01-02');

    await expect(page.getByText('Spiral Galaxy')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Deselect' })).toBeVisible();
    await expectNoHorizontalOverflow(page);
  });

  test('toggles the selection of the current image', async ({ page }) => {
    await gotoReady(page, '/apod/2024-01-02');

    // The image is already selected, so the control offers to deselect; the
    // Mocked endpoint resolves successfully and the button stays interactive.
    const deselect = page.getByRole('button', { name: 'Deselect' });
    await deselect.click();
    await expect(deselect).toBeVisible();
  });
});

test.describe('apod random of the day', () => {
  test('switches from today to the random tab', async ({ page }) => {
    await gotoReady(page, '/apod');
    await page.getByRole('tab', { name: 'Random' }).click();

    await expect(page).toHaveURL(/\/apod\/random/);
  });

  test('shows the daily pick with a link to its date', async ({ page }) => {
    await gotoReady(page, '/apod/random');

    await expect(page.getByText('Spiral Galaxy')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Open' })).toHaveAttribute(
      'href',
      '/apod/2024-01-02'
    );
    await expectNoHorizontalOverflow(page);
  });

  test('switches from random to the library tab', async ({ page }) => {
    await gotoReady(page, '/apod/random');
    await page.getByRole('tab', { name: 'Library' }).click();

    await expect(page).toHaveURL(/\/apod\/list/);
  });

  test('shows an empty state with no images', async ({ context, page }) => {
    await setupSession(context, 'empty');
    await gotoReady(page, '/apod/random');

    await expect(page.getByText('No APODs selected')).toBeVisible();
  });
});

test.describe('apod library', () => {
  test('lists the selected images', async ({ page, context }) => {
    await setupSession(context);
    await gotoReady(page, '/apod/list');

    await expect(page.getByText('Spiral Galaxy')).toBeVisible();
    await expect(page.getByText('Nebula')).toBeVisible();
    await expectNoHorizontalOverflow(page);
  });

  test('shows an empty state with no images', async ({ context, page }) => {
    await setupSession(context, 'empty');
    await gotoReady(page, '/apod/list');

    await expect(page.getByText('No APODs selected')).toBeVisible();
  });
});
