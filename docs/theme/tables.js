// Labels each table cell with its column name, for the stacked phone layout in
// tables.css. The roles keep it a table for screen readers once it is stacked.
document.querySelectorAll('.table-wrapper table').forEach((table) => {
    const labels = [...table.querySelectorAll('thead th')].map((th) => th.textContent.trim());

    table.setAttribute('role', 'table');
    table.querySelectorAll('thead, tbody').forEach((group) => group.setAttribute('role', 'rowgroup'));
    table.querySelectorAll('tr').forEach((row) => row.setAttribute('role', 'row'));
    table.querySelectorAll('thead th').forEach((th) => th.setAttribute('role', 'columnheader'));

    table.querySelectorAll('tbody tr').forEach((row) => {
        [...row.cells].forEach((cell, i) => {
            cell.setAttribute('role', 'cell');
            if (labels[i]) cell.dataset.label = labels[i];
        });
    });
});
