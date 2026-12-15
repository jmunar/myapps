// Invest tab: three charts and the month detail. The server renders every
// figure and list; this only draws from the JSON payload `updateInvestCharts`
// receives and fills the account dropdowns with `new Option`, which sets text,
// never HTML. Kept out of the Rust source so neither braces nor quotes need
// escaping.
(function () {
    var root = document.getElementById('invest-root');
    if (!root) return;
    var allLabel = root.dataset.all || 'All';
    var charts = {};
    var payload = null;
    var PALETTE = ['#1A6B5A', '#C8812A', '#3B6FB6', '#8E5BA8', '#B8423A', '#6B6B6B'];

    function make(id, config) {
        var canvas = document.getElementById(id);
        if (!canvas) return;
        if (charts[id]) charts[id].destroy();
        charts[id] = new Chart(canvas, config);
    }

    function fmt(v) {
        return Number(v).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    }

    function baseOptions(extra) {
        var o = {
            responsive: true,
            maintainAspectRatio: false,
            plugins: { legend: { display: true, labels: { boxWidth: 12, font: { size: 11 } } } },
            scales: {
                x: { ticks: { maxRotation: 45, font: { size: 11 } } },
                y: { ticks: { callback: function (v) { return v.toLocaleString(); } } }
            }
        };
        for (var k in extra) o[k] = extra[k];
        return o;
    }

    function fillSelect(sel, items, withAll) {
        if (!sel) return;
        var keep = sel.value;
        sel.length = 0;
        if (withAll) sel.add(new Option(allLabel, ''));
        items.forEach(function (a) { sel.add(new Option(a[1], String(a[0]))); });
        if (keep) sel.value = keep;
    }

    function monthDetail(i) {
        var box = document.getElementById('invest-month');
        if (!box || !payload) return;
        var m = payload.months[i];
        box.textContent = '';
        var h = document.createElement('h3');
        h.textContent = m.label;
        box.appendChild(h);
        var ul = document.createElement('ul');
        m.gains.forEach(function (g) {
            var li = document.createElement('li');
            li.textContent = g[1] + ': ' + fmt(g[2]);
            ul.appendChild(li);
        });
        payload.flows.filter(function (f) { return f.date.slice(0, 7) === m.label; })
            .forEach(function (f) {
                var li = document.createElement('li');
                li.textContent = f.date + ' ' + f.account + ': ' + fmt(f.amount) +
                    (f.tax ? ' (' + payload.labels.tax + ' ' + fmt(f.tax) + ')' : '');
                ul.appendChild(li);
            });
        box.appendChild(ul);
        box.style.display = '';
    }

    function savingsChart(p) {
        var L = p.labels;
        var cum = 0;
        var months = p.months;
        var cumulative = months.map(function (m) { cum += m.savings; return cum; });
        var sets = [
            { type: 'bar', label: L.earnings, data: months.map(function (m) { return m.lines.earnings; }), backgroundColor: '#1A6B5A', stack: 's' }
        ];
        if (p.hasDividends) {
            sets.push({ type: 'bar', label: L.dividends, data: months.map(function (m) { return m.lines.dividends; }), backgroundColor: '#8E5BA8', stack: 's' });
            sets.push({ type: 'bar', label: L.price, data: months.map(function (m) { return m.lines.price; }), backgroundColor: '#C8812A', stack: 's' });
        } else {
            sets.push({ type: 'bar', label: L.gain, data: months.map(function (m) { return m.lines.gain; }), backgroundColor: '#C8812A', stack: 's' });
        }
        sets.push({ type: 'bar', label: L.tax, data: months.map(function (m) { return m.lines.tax; }), backgroundColor: '#B8423A', stack: 's' });
        sets.push({ type: 'bar', label: L.unsplit, data: months.map(function (m) { return m.lines.unsplit; }), backgroundColor: '#B0B0B0', stack: 's' });
        sets.push({ type: 'line', label: L.cumulative, data: cumulative, borderColor: '#222', backgroundColor: '#222', tension: 0.2, pointRadius: 3 });
        make('invest-savings-canvas', {
            type: 'bar',
            data: { labels: months.map(function (m) { return m.label; }), datasets: sets },
            options: baseOptions({
                onClick: function (evt, elems) { if (elems.length > 0) monthDetail(elems[0].index); }
            })
        });
    }

    function selectedAccount() {
        var sel = document.getElementById('invest-account');
        return sel && sel.value ? Number(sel.value) : null;
    }

    function valueChart() {
        var p = payload, L = p.labels, acc = selectedAccount();
        var inv = [], val = [];
        p.points.forEach(function (pt) {
            var i = 0, v = 0;
            pt.accounts.forEach(function (a) {
                if (acc === null || a[0] === acc) { i += a[1]; v += a[2]; }
            });
            inv.push(i);
            val.push(v);
        });
        make('invest-value-canvas', {
            type: 'line',
            data: {
                labels: p.points.map(function (pt) { return pt.date; }),
                datasets: [
                    // Not stacked: a gain below zero must cut into the invested band.
                    { label: L.invested, data: inv, borderColor: '#B0B0B0', backgroundColor: 'rgba(176,176,176,0.35)', fill: 'origin', stepped: true, pointRadius: 0 },
                    { label: L.value, data: val, borderColor: '#1A6B5A', backgroundColor: '#1A6B5A', fill: false, tension: 0.2, pointRadius: 3 }
                ]
            },
            options: baseOptions({})
        });
        var sets = [];
        var colour = 0;
        p.accounts.forEach(function (a) {
            if (acc !== null && a[0] !== acc) return;
            sets.push({
                label: a[1],
                backgroundColor: PALETTE[colour++ % PALETTE.length],
                data: p.months.map(function (m) {
                    var g = m.gains.filter(function (x) { return x[0] === a[0]; })[0];
                    return g ? g[2] : 0;
                })
            });
        });
        make('invest-gain-canvas', {
            type: 'bar',
            data: { labels: p.months.map(function (m) { return m.label; }), datasets: sets },
            options: baseOptions({})
        });
    }

    window.showInvestEmpty = function () {
        Object.keys(charts).forEach(function (k) { charts[k].destroy(); });
        charts = {};
    };

    window.updateInvestCharts = function (p) {
        payload = p;
        fillSelect(document.getElementById('invest-account'), p.accounts, true);
        fillSelect(document.getElementById('invest-flow-account'), p.trackedManual, false);
        fillSelect(document.getElementById('invest-rule-account'), p.trackedManual, false);
        var sel = document.getElementById('invest-account');
        if (sel) sel.onchange = valueChart;
        var box = document.getElementById('invest-month');
        if (box) box.style.display = 'none';
        if (p.months.length === 0) return;
        savingsChart(p);
        valueChart();
    };
})();
