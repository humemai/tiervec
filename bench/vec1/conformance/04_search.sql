-- search in the exact modes (a table never rebuilt, 'none' and 'flat'): the three forms of the argument, the order, the filters.
CREATE VIRTUAL TABLE t USING vec1(vector, color, size, price);
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
INSERT INTO t(rowid, vector, color, size, price)
SELECT i, vec1_from_json('[' || ((i * 37) % 101) || ',' || ((i * 53) % 103) || ',' || ((i * 71) % 107) || ',' || ((i * 11) % 97) || ']'),
       CASE i % 4 WHEN 0 THEN 'red' WHEN 1 THEN 'blue' WHEN 2 THEN 'green' ELSE NULL END,
       i % 7,
       CASE WHEN i % 5 = 0 THEN NULL ELSE i * 1.5 END
FROM n;
SELECT count(*) FROM t;
-- the three forms of K: an integer, the object, LIMIT
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 5);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{"K":5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:0.5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:2}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, streaming:0}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe_slack:1.5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]')) LIMIT 5;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), NULL) LIMIT 5;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{nprobe:0.5}') LIMIT 5;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 10) LIMIT 5;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 5) LIMIT 10;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5}') LIMIT 3;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '5');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 5.0);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:"5"}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 5) LIMIT 0;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 0);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:0}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]')) LIMIT 0;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 1000);
SELECT count(*) FROM t(vec1_from_json('[50,50,50,50]'), 1000);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]')) LIMIT 1000;
-- the order is ascending in the distance, and the distance is the squared L2 distance
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 8);
SELECT rowid, distance, vec1_l2_distance(vector, vec1_from_json('[50,50,50,50]')) FROM t(vec1_from_json('[50,50,50,50]'), 8);
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 8) ORDER BY distance DESC;
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 8) ORDER BY rowid;
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 8) WHERE distance < 3000;
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 8) WHERE distance < 3000 ORDER BY distance LIMIT 3;
-- the columns of a hit
SELECT rowid, vec1_to_json(vector), color, size, price FROM t(vec1_from_json('[50,50,50,50]'), 3);
SELECT * FROM t(vec1_from_json('[50,50,50,50]'), 2);
SELECT rowid, vec1_l2_distance(vector, vec1_from_json('[10,20,30,40]')) AS d FROM t(vec1_from_json('[50,50,50,50]'), 10) ORDER BY d LIMIT 3;
-- the query as a bound parameter and as a column of another table
SELECT rowid FROM t(x'00004842000048420000484200004842', 3);
WITH q(v) AS (SELECT vector FROM t WHERE rowid = 7) SELECT t.rowid, distance FROM q, t(q.v, 4);
SELECT a.rowid, b.rowid FROM t AS a, t(a.vector, 2) AS b WHERE a.rowid <= 3 ORDER BY a.rowid, b.rowid;
-- filters on the metadata columns, pushed into the search: the same K rows that match
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'red';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'red' AND size < 4;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size > 4;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size >= 4;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size <= 1;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size < 2 AND size > 0;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color IS NULL;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color IS NOT NULL;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color IS 'blue';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color IS NOT 'blue';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE price IS NULL;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE price > 30.5;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE price < 30 AND price IS NOT NULL;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color IN ('red', 'green');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size IN (1, 2, 3) AND color = 'blue';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE size IN ();
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'purple';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'red' COLLATE NOCASE;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'RED';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]')) WHERE color = 'red' LIMIT 4;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 1000) WHERE color = 'red';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 10) WHERE size = 3 + 1;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 10) WHERE size = '3';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE color = 'red' OR color = 'blue';
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE rowid > 30;
--@differs tiervec searches among the listed rowids; vec1 searches all rows and then drops the others
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE rowid IN (3, 4, 5, 6, 7, 8);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 6) WHERE rowid % 2 = 0;
-- a query vector that is refused
SELECT rowid FROM t(vec1_from_json('[1,2,3]'), 3);
SELECT rowid FROM t(vec1_from_json('[1,2,3,4,5]'), 3);
SELECT rowid FROM t(NULL, 3);
SELECT rowid FROM t(42, 3);
SELECT rowid FROM t('abcd', 3);
SELECT rowid FROM t(vec1_from_json('[1,2,nan,4]'), 3);
SELECT rowid FROM t(vec1_from_json('[1,inf,3,4]'), 3);
-- the options that are refused
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'));
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), NULL);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{nprobe:0.5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), -1);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:-5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:3.5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:"x"}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 33554433);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 33554432) LIMIT 2;
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:0}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:-0.5}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:"x"}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nosuch:1}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5, nprobe:null}');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 'hello');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), x'0102');
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), '{K:5}', 3);
-- the default nprobe of the connection
SELECT vec1_config('nprobe', 0.5);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 5);
SELECT vec1_config('nprobe', 0.05);
-- a table with no row
CREATE VIRTUAL TABLE e USING vec1(vector, m);
SELECT rowid FROM e(vec1_from_json('[1,2,3]'), 5);
SELECT rowid FROM e(NULL, 5);
SELECT rowid FROM e(vec1_from_json('[1,2,3]'));
SELECT rowid FROM e(vec1_from_json('[1,2,nan]'), 5);
SELECT count(*) FROM e;
-- one row
INSERT INTO e(vector, m) VALUES (vec1_from_json('[1,2,3]'), 'only');
SELECT rowid, distance, m FROM e(vec1_from_json('[1,2,4]'), 5);
SELECT rowid FROM e(vec1_from_json('[1,2,4]'), 5) WHERE m = 'none';
-- a search sees a change at once
DELETE FROM t WHERE rowid IN (7, 8, 9);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 10);
UPDATE t SET vector = vec1_from_json('[50,50,50,51]') WHERE rowid = 1;
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 3);
INSERT INTO t(rowid, vector, color) VALUES (1000, vec1_from_json('[50,50,50,50]'), 'new');
SELECT rowid, distance FROM t(vec1_from_json('[50,50,50,50]'), 3);
SELECT rowid FROM t(vec1_from_json('[50,50,50,50]'), 3) WHERE color = 'new';
