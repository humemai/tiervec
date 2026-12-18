-- the conflict clauses of INSERT and UPDATE on a rowid that exists (humemai/tiervec#721)
CREATE VIRTUAL TABLE t USING vec1(vector, color);
INSERT INTO t(rowid, vector, color) VALUES (1, vec1_from_json('[1,2]'), 'a');
INSERT INTO t(rowid, vector, color) VALUES (2, vec1_from_json('[3,4]'), 'b');
INSERT INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[5,6]'), 'c');
INSERT INTO t(rowid, vector, color) VALUES (1, vec1_from_json('[9,9]'), 'dup');
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
INSERT OR REPLACE INTO t(rowid, vector, color) VALUES (1, vec1_from_json('[9,9]'), 'replaced');
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
SELECT rowid FROM t(vec1_from_json('[9,9]'), 1);
REPLACE INTO t(rowid, vector, color) VALUES (2, vec1_from_json('[8,8]'), 'replaced too');
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
SELECT rowid FROM t(vec1_from_json('[3,4]'), 1);
INSERT OR IGNORE INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[7,7]'), 'ignored');
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
INSERT OR ABORT INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[7,7]'), 'aborted');
INSERT OR FAIL INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[7,7]'), 'failed');
INSERT OR ROLLBACK INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[7,7]'), 'rolled back');
INSERT OR IGNORE INTO t(rowid, vector, color) VALUES (10, vec1_from_json('[1,1]'), 'ten'), (3, vec1_from_json('[7,7]'), 'ignored'), (11, vec1_from_json('[2,2]'), 'eleven');
SELECT rowid, color FROM t ORDER BY rowid;
INSERT OR REPLACE INTO t(rowid, vector, color) VALUES (12, vec1_from_json('[1,1]'), 'twelve'), (3, vec1_from_json('[7,7]'), 'three again');
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
INSERT OR IGNORE INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[1,2,3]'), 'wrong size');
INSERT OR REPLACE INTO t(rowid, vector, color) VALUES (3, vec1_from_json('[1,2,3]'), 'wrong size');
UPDATE t SET rowid = 2 WHERE rowid = 1;
UPDATE OR IGNORE t SET rowid = 2 WHERE rowid = 1;
SELECT rowid, color FROM t ORDER BY rowid;
UPDATE OR REPLACE t SET rowid = 2 WHERE rowid = 1;
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
SELECT rowid FROM t(vec1_from_json('[9,9]'), 20) ORDER BY rowid;

-- an equality on the rowid with another type than an integer
CREATE VIRTUAL TABLE r USING vec1(vector, color);
INSERT INTO r(rowid, vector, color) VALUES (5, vec1_from_json('[1,2]'), 'five');
INSERT INTO r(rowid, vector, color) VALUES (6, vec1_from_json('[3,4]'), 'six');
SELECT rowid, color FROM r WHERE rowid = 5;
SELECT rowid, color FROM r WHERE rowid = 5.0;
SELECT rowid, color FROM r WHERE rowid = '5';
SELECT rowid, color FROM r WHERE rowid = '5.0';
SELECT rowid, color FROM r WHERE rowid = 5.5;
SELECT rowid, color FROM r WHERE rowid = 'five';
SELECT rowid, color FROM r WHERE rowid = NULL;
SELECT rowid, color FROM r WHERE rowid IN (5.0, '6', 7);
SELECT rowid, color FROM r WHERE rowid = x'35';
UPDATE r SET color = 'five (updated)' WHERE rowid = 5.0;
UPDATE r SET color = 'six (updated)' WHERE rowid = '6';
UPDATE r SET color = 'nothing' WHERE rowid = 5.5;
SELECT rowid, color FROM r ORDER BY rowid;
DELETE FROM r WHERE rowid = 5.5;
DELETE FROM r WHERE rowid = '6';
SELECT rowid, color FROM r ORDER BY rowid;
DELETE FROM r WHERE rowid = 5.0;
SELECT count(*) FROM r;
INSERT INTO r(rowid, vector, color) VALUES (7.0, vec1_from_json('[1,2]'), 'real');
INSERT INTO r(rowid, vector, color) VALUES ('8', vec1_from_json('[1,2]'), 'text');
INSERT INTO r(rowid, vector, color) VALUES (9.5, vec1_from_json('[1,2]'), 'fraction');
INSERT INTO r(rowid, vector, color) VALUES ('abc', vec1_from_json('[1,2]'), 'word');
SELECT rowid, color FROM r ORDER BY rowid;

-- another schema
ATTACH DATABASE ':memory:' AS aux;
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
CREATE VIRTUAL TABLE aux.a USING vec1(vector, color);
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
INSERT INTO a(vector, color) VALUES (vec1_from_json('[1,2]'), 'attached');
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
SELECT rowid, color FROM aux.a;
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
SELECT rowid FROM aux.a(vec1_from_json('[1,2]'), 1);
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
DROP TABLE aux.a;
--@differs vec1 makes the table in the other schema; tiervec refuses it with a message (its index tables are made in main)
CREATE VIRTUAL TABLE temp.b USING vec1(vector, color);

-- an IN list longer than SQLite's limit of variables (32766), as a subquery
CREATE VIRTUAL TABLE big USING vec1(vector, c0);
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50000)
INSERT INTO big(rowid, vector, c0) SELECT i, vec1_from_json('[' || (i % 97) || ',' || (i % 89) || ']'), i FROM n;
SELECT count(*) FROM big(vec1_from_json('[1,2]'), 100000) WHERE c0 IN (SELECT value FROM generate_series(1, 40000));
SELECT count(*) FROM big(vec1_from_json('[1,2]'), 100000) WHERE c0 IN (SELECT i FROM (WITH RECURSIVE m(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM m WHERE i < 40000) SELECT i FROM m));
--@only tiervec
INSERT INTO big(cmd, arg) VALUES ('rebuild', '{index:"graph"}');
--@only tiervec
SELECT count(*) FROM big(vec1_from_json('[1,2]'), '{K:100000, nprobe:0.999}') WHERE c0 IN (SELECT i FROM (WITH RECURSIVE m(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM m WHERE i < 40000) SELECT i FROM m));

-- a zero vector under the cosine distance
CREATE VIRTUAL TABLE z USING vec1(vector);
INSERT INTO z(rowid, vector) VALUES (1, vec1_from_json('[0,0]'));
INSERT INTO z(rowid, vector) VALUES (2, vec1_from_json('[1,0]'));
INSERT INTO z(rowid, vector) VALUES (3, vec1_from_json('[0,1]'));
INSERT INTO z(cmd, arg) VALUES ('rebuild', '{index:"flat", distance:"cos"}');
--@sorted
SELECT rowid, distance FROM z(vec1_from_json('[1,0]'), 3);
--@sorted
SELECT rowid, distance FROM z(vec1_from_json('[0,0]'), 3);
--@only tiervec
INSERT INTO z(cmd, arg) VALUES ('rebuild', '{index:"graph", distance:"cos"}');
--@only tiervec
SELECT rowid, distance FROM z(vec1_from_json('[1,0]'), 3);
--@only tiervec
SELECT rowid, distance FROM z(vec1_from_json('[0,0]'), 3);

-- the smallest and the largest rowid
CREATE VIRTUAL TABLE m USING vec1(vector);
INSERT INTO m(rowid, vector) VALUES (-9223372036854775808, vec1_from_json('[1,2]'));
INSERT INTO m(rowid, vector) VALUES (9223372036854775807, vec1_from_json('[3,4]'));
INSERT INTO m(rowid, vector) VALUES (0, vec1_from_json('[5,6]'));
SELECT rowid FROM m ORDER BY rowid;
SELECT count(*) FROM m;
SELECT rowid FROM m WHERE rowid = -9223372036854775808;
DELETE FROM m WHERE vec1_to_json(vector) = '[1,2]';
SELECT rowid FROM m ORDER BY rowid;

-- a rename: vec1 renames its shadow tables (xRename); tiervec cannot (rusqlite has no xRename), the table then says it was renamed
CREATE VIRTUAL TABLE rn USING vec1(vector);
INSERT INTO rn(vector) VALUES (vec1_from_json('[1,2]'));
--@differs vec1 renames the table with its shadow tables; tiervec leaves the shadow tables under the old name and the table says so when it is used
ALTER TABLE rn RENAME TO rn2;
--@differs as above
SELECT count(*) FROM rn2;
