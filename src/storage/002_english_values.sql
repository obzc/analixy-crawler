-- Values stored by the earlier Turkish build; the table filter matches on them.
UPDATE url_grid SET indexable = CASE indexable WHEN 'Evet' THEN 'Yes' WHEN 'Hayır' THEN 'No' ELSE indexable END;
