import { test, expect } from '../../../fixtures/test'
import { EuclidRuleBuilder } from '../../../pages/euclid-page'

/**
 * The list-type condition editor: `card_bins` is declared `str_value_array`, so the field renders a
 * value list rather than a text box, and a few hundred BINs can arrive by CSV rather than by hand.
 *
 * The value list is not a SearchableSelect — the choices are the merchant's own BINs — so these
 * locators address its own input, chips and confirmation rather than the portal-rendered dropdown
 * the enum specs use.
 */

test.use({ viewport: { width: 1600, height: 1200 } })

test.describe('BIN list conditions', () => {
  let euclid: EuclidRuleBuilder

  test.beforeEach(async ({ sharedPage }) => {
    euclid = new EuclidRuleBuilder(sharedPage)
    await euclid.goto('/routing/rules/new')
    await euclid.addRuleBlock()
    await euclid.selectCondLhs(0, 'card_bins')
  })

  /** Raises the paste event itself, which is what commits a list; typing does not. */
  async function pasteInto(input: ReturnType<typeof valueList>, text: string) {
    await input.evaluate((el, value) => {
      const data = new DataTransfer()
      data.setData('text', value)
      el.dispatchEvent(
        new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })
      )
    }, text)
  }

  /** The value list for the first condition of the first rule block. */
  function valueList() {
    return euclid.ruleBlock(0).locator('[data-cy="cond-val"]').first()
  }

  test('a pasted list takes effect without leaving the field', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')
    await input.focus()

    await pasteInto(input, '424242,525252,626262')

    // The values land on the paste itself, with no click elsewhere to commit them.
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(3)
    await expect(input).toBeFocused()
  })

  test('a pasted spreadsheet column is split into its values', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await pasteInto(input, 'card_bins\n424242\n525252\n626262\n')

    // Newlines separate values and the header is not one, so this is three BINs and not one blob.
    await expect(list.locator('button[aria-label^="Remove 424242"]')).toHaveCount(1)
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(3)
  })

  test('a pasted value the key rejects is confirmed before it lands', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await pasteInto(input, '424242,4242,525252')

    await expect(list.locator('text=expected 6 characters, got 4')).toBeVisible()
    // Nothing is added while the confirmation is open.
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(0)
  })

  test('shows the key its own example values in the empty field', async () => {
    const input = valueList().locator('input[aria-label="Add a value"]')

    await expect(input).toHaveAttribute('placeholder', 'e.g. 424242, 525252')

    // The example follows the key, so an 8-digit key never suggests a value it would reject.
    await euclid.selectCondLhs(0, 'extended_card_bins')
    await expect(input).toHaveAttribute('placeholder', 'e.g. 42424242, 52525252')
  })

  test('offers a sample CSV built from the key', async ({ sharedPage }) => {
    const [download] = await Promise.all([
      sharedPage.waitForEvent('download'),
      valueList().locator('[data-cy="value-list-sample"]').click(),
    ])

    expect(download.suggestedFilename()).toBe('card_bins-sample.csv')

    const stream = await download.createReadStream()
    const chunks: Buffer[] = []
    for await (const chunk of stream) chunks.push(chunk as Buffer)

    // The header is the key itself, so an uploaded copy of this file parses as the list it names.
    expect(Buffer.concat(chunks).toString()).toBe('card_bins\n424242\n525252\n626262\n')
  })

  test('offers only membership operators for a list field', async () => {
    const operator = euclid.ruleBlock(0).locator('select.cond-select').first()

    await expect(operator.locator('option')).toHaveCount(2)
    await expect(operator.locator('option', { hasText: 'is one of' }).first()).toHaveCount(1)
    await expect(operator.locator('option', { hasText: 'is not one of' }).first()).toHaveCount(1)
  })

  test('adds typed values and removes them again', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await input.fill('424242')
    await input.press('Enter')
    await input.fill('555555')
    await input.press('Enter')
    await expect(list.getByText('2 values', { exact: true })).toBeVisible()

    await list.getByRole('button', { name: 'Remove 424242' }).click()
    await expect(list.getByText('1 value', { exact: true })).toBeVisible()
  })

  test('splits a comma-separated run into separate values', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await input.fill('424242,555555,401288')
    await input.press('Enter')
    await expect(list.getByText('3 values', { exact: true })).toBeVisible()
  })

  test('discards a reviewed list on cancel', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    // A list is only held for review when some of it fails the key; a clean one is added outright.
    await pasteInto(input, '424242, 555555, 4012')

    const confirmation = list.locator('[data-cy="value-list-confirm"]')
    await expect(confirmation).toContainText('2 values to add')

    await confirmation.getByRole('button', { name: 'Cancel' }).click()
    await expect(confirmation).toHaveCount(0)
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(0)
  })

  test('a value typed to the key width is taken without confirming it', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await input.pressSequentially('424242')

    // Six digits is a whole BIN, so there is nothing left to confirm with Enter.
    await expect(list.locator('button[aria-label="Remove 424242"]')).toHaveCount(1)
    await expect(input).toHaveValue('')
  })

  test('backspace opens the last value rather than discarding it', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')
    await input.pressSequentially('424242')
    await input.pressSequentially('525252')

    await input.press('Backspace')

    // The value it reached comes back to be edited, one character shorter.
    await expect(input).toHaveValue('52525')
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(1)
  })

  test('a value already added can be clicked to correct it', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')
    await input.pressSequentially('424242')
    await input.pressSequentially('525252')

    await list.getByRole('button', { name: 'Edit 424242' }).click()

    // It moves into the field to be edited, and does not re-add itself on the way.
    await expect(input).toHaveValue('424242')
    await expect(list.locator('button[aria-label="Remove 424242"]')).toHaveCount(0)
    await expect(list.locator('button[aria-label="Remove 525252"]')).toHaveCount(1)
  })

  test('a typed value the key rejects is not added', async () => {
    const list = valueList()
    const input = list.locator('input[aria-label="Add a value"]')

    await input.fill('42424')
    await input.press('Enter')

    // It stays in the field with the reason rather than becoming a chip the API would refuse.
    await expect(list.getByText('expected 6 characters, got 5')).toBeVisible()
    await expect(list.locator('button[aria-label^="Remove "]')).toHaveCount(0)
    await expect(input).toHaveValue('42424')
  })

  test('uploads a CSV, counting duplicates and rejections before adding', async () => {
    const list = valueList()
    // A header row, two good BINs, one too short, and a repeat of the first.
    const csv = ['bin', '424242', '555555', '4242', '424242'].join('\n')

    await list.locator('input[type="file"]').setInputFiles({
      name: 'bins.csv',
      mimeType: 'text/csv',
      buffer: Buffer.from(csv),
    })

    const confirmation = list.locator('[data-cy="value-list-confirm"]')
    await expect(confirmation).toBeVisible()
    await expect(confirmation).toContainText('2 values to add')
    await expect(confirmation).toContainText('1 duplicate')
    await expect(confirmation).toContainText('1 invalid')
    await expect(confirmation).toContainText('expected 6 characters')

    await confirmation.getByRole('button', { name: 'Add 2 values' }).click()
    await expect(confirmation).toHaveCount(0)
    await expect(list.getByText('2 values', { exact: true })).toBeVisible()
  })

  test('collapses a long uploaded list', async () => {
    const list = valueList()
    const csv = Array.from({ length: 50 }, (_, index) => String(index).padStart(6, '0')).join('\n')

    await list.locator('input[type="file"]').setInputFiles({
      name: 'bins.csv',
      mimeType: 'text/csv',
      buffer: Buffer.from(csv),
    })
    await list.getByRole('button', { name: 'Add 50 values' }).click()

    await expect(list.getByText('50 values', { exact: true })).toBeVisible()
    // Eight chips are shown; the rest sit behind the toggle.
    await expect(list.getByRole('button', { name: '+42 more' })).toBeVisible()
    await list.getByRole('button', { name: '+42 more' }).click()
    await expect(list.getByRole('button', { name: 'Show fewer' })).toBeVisible()
  })
})
