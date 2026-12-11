(id, value) => {
  const select = document.querySelector('[data-tuic-select="' + id + '"]');
  if (!select) return false;
  select.removeAttribute('data-tuic-select');
  if (value !== null) {
    select.value = value;
    select.dispatchEvent(new Event('input', { bubbles: true }));
    select.dispatchEvent(new Event('change', { bubbles: true }));
  }
  return true;
}
